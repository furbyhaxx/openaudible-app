#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use hobel::{MediaControls, Player, PlayerState, Waker};

use crate::api::{AudioTrack, Client, PlaySession};
use crate::local::LocalTrack;
use crate::model::{Book, Bookmark, SleepTimer};

#[path = "player_local.rs"]
mod local;
#[path = "player_media.rs"]
mod media;
#[path = "player_sleep.rs"]
mod sleep;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use local::resolve_local_track_path_cancellable;
pub use local::{local_track_at, resolve_local_track_path};
pub(crate) use media::listened_secs;
use media::{
    FocusPhase, PollOutcome, live_position, poll_player, track_at, track_at_list, track_position,
};
pub use sleep::{
    MotionCapability, SLEEP_EXTEND_OPTIONS, SLEEP_FADE_SECS, SLEEP_NEAR_EXPIRY_SECS, SleepSettings,
};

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

#[derive(Clone, Debug, PartialEq)]
pub enum RemoteCommand {
    Play,
    Pause,
    Seek {
        track_index: usize,
        track_position: f64,
        book_position: f64,
    },
    SwitchTrack {
        track_index: usize,
        track_position: f64,
        book_position: f64,
        playing: bool,
    },
}

pub(super) enum Source {
    Demo,
    Standby,
    Live {
        client: Client,
        session: PlaySession,
        track: usize,
        player: Player,
    },
    PublicStream {
        tracks: Vec<AudioTrack>,
        cookie: Option<String>,
        track: usize,
        player: Player,
    },
    Local {
        tracks: Vec<LocalTrack>,
        track: usize,
        player: Player,
    },
    Remote {
        tracks: Vec<crate::api::AudioTrack>,
        track: usize,
    },
}

pub(super) enum Transport {
    Paused,
    Playing { clock: f64 },
}

#[derive(Clone, Copy)]
pub(super) enum Timer {
    Off,
    Minutes { minutes: u32, due: f64 },
    Chapters { count: u32, end: f64 },
    Book { end: f64 },
}

#[derive(Default)]
struct ListenTracker {
    anchor: Option<(f64, f64)>,
    banked_wall: f64,
    pending_secs: f64,
}

impl ListenTracker {
    fn bank(&mut self, position: f64, rate: f32) {
        if let Some((_, last_pos)) = &mut self.anchor {
            let advance = (position - *last_pos).max(0.0);
            self.banked_wall += advance / f64::from(rate.max(0.1));
            *last_pos = position;
        }
    }

    fn commit(&mut self, now: f64, position: f64, rate: f32, playing: bool) {
        if let Some((last_clock, last_pos)) = self.anchor {
            let elapsed = now - last_clock;
            if elapsed.is_finite() && elapsed > 0.0 {
                let tail = (position - last_pos).max(0.0) / f64::from(rate.max(0.1));
                let played = self.banked_wall + tail;
                let delta = if played.is_finite() && played > 0.0 && played <= elapsed * 1.25 + 1.0
                {
                    played.min(elapsed)
                } else {
                    0.0
                };
                self.pending_secs += delta;
                self.banked_wall = 0.0;
                self.anchor = playing.then_some((now, position));
            } else if !playing {
                self.banked_wall = 0.0;
                self.anchor = None;
            }
        } else if playing && now.is_finite() {
            self.banked_wall = 0.0;
            self.anchor = Some((now, position));
        }
    }
}

pub(super) struct Active {
    pub(super) book: Book,
    pub(super) source: Source,
    transport: Transport,
    pub(super) timer: Timer,
    pub(super) position: f64,
    pub(super) last_chapter: Option<usize>,
    pub(super) artwork: Option<Vec<u8>>,
    listen: ListenTracker,
}

/// What one poll changed: the play state, sleep timer, chapter or error (`status`), whether
/// the position crossed a whole second, and whether the sleep timer just stopped playback
/// (`slept`, which also keeps the queue from starting the next book).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub status: bool,
    pub second: bool,
    /// A system media control changed the playback cursor.
    pub sought: bool,
    /// Playback continued after a focus grant, without a new user play request.
    pub focus_resume: bool,
    pub slept: bool,
}

/// How often the background clock asks for a poll while a sleep timer runs, so the timer
/// ends playback on time. Frames are not drawn on a locked screen.
#[cfg(not(target_arch = "wasm32"))]
const TIMER_INTERVAL_MS: u64 = 500;
#[cfg(not(target_arch = "wasm32"))]
const FADE_INTERVAL_MS: u64 = 200;

/// How often it asks while only playing: position, chapter and the progress checkpoints
/// keep moving with the screen off, bounded well below the five-second listening cap.
#[cfg(not(target_arch = "wasm32"))]
const CHECKPOINT_INTERVAL_MS: u64 = 2_000;

#[derive(Clone, Debug)]
pub(crate) struct FailedLocal {
    pub track: LocalTrack,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub track_index: usize,
    pub position: f64,
    pub reason: String,
}
pub struct PlaybackController {
    pub(super) active: Option<Active>,
    pub(super) controls: MediaControls,
    pub(super) wake: Option<Waker>,
    /// Alive while the background clock thread should keep polling; dropping it stops the
    /// thread. Holds the interval in milliseconds to wait between polls.
    watchdog: Option<Arc<AtomicU64>>,
    remote_commands: Vec<RemoteCommand>,
    pub rate: f32,
    pub skip: (u32, u32),
    pub error: Option<String>,
    failed_track: Option<LocalTrack>,
    failed_local: Option<FailedLocal>,
    #[cfg(not(target_arch = "wasm32"))]
    failed_cached: Option<(String, usize, String)>,
    #[cfg(not(target_arch = "wasm32"))]
    cached_stream_retried: Option<(String, usize)>,
    retry_target: Option<f64>,
    transition_seq: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pending_transition: Option<local::PendingTransition>,
    #[cfg(not(target_arch = "wasm32"))]
    prefetch: Option<local::PrefetchTask>,
    /// The clock reading of the latest poll or timer change, so a view can show time left.
    pub(super) clock: f64,
    /// Downloaded and cached server tracks; a stored track plays from disk instead of the network.
    pub(crate) files: crate::downloads::Store,
    pub(super) sleep_settings: SleepSettings,
    motion: sleep::MotionController,
    focus: FocusPhase,
    focus_epoch: u64,
    pending_focus_play: bool,
    pub(super) volume: f32,
}

impl Default for PlaybackController {
    fn default() -> Self {
        Self {
            active: None,
            controls: MediaControls::new("OpenAudible"),
            wake: None,
            watchdog: None,
            remote_commands: Vec::new(),
            rate: 1.0,
            skip: (15, 30),
            error: None,
            failed_track: None,
            failed_local: None,
            #[cfg(not(target_arch = "wasm32"))]
            failed_cached: None,
            #[cfg(not(target_arch = "wasm32"))]
            cached_stream_retried: None,
            retry_target: None,
            transition_seq: 0,
            #[cfg(not(target_arch = "wasm32"))]
            pending_transition: None,
            #[cfg(not(target_arch = "wasm32"))]
            prefetch: None,
            clock: 0.0,
            files: crate::downloads::Store::default(),
            sleep_settings: SleepSettings::default(),
            motion: sleep::MotionController::default(),
            focus: FocusPhase::Idle,
            focus_epoch: 0,
            pending_focus_play: false,
            volume: 1.0,
        }
    }
}

impl PlaybackController {
    pub fn setup(&mut self, wake: Waker) {
        self.controls = MediaControls::new("OpenAudible");
        self.controls.set_waker(wake.clone());
        self.wake = Some(wake);
    }

    pub(crate) fn set_wake_if_unset(&mut self, wake: Waker) {
        if self.wake.is_none() {
            self.controls.set_waker(wake.clone());
            self.wake = Some(wake);
        }
    }

    /// The local file whose playback just failed with a decode-type error, once.
    pub fn take_failed_track(&mut self) -> Option<LocalTrack> {
        self.failed_track.take()
    }

    pub(crate) fn take_failed_local(&mut self) -> Option<FailedLocal> {
        self.failed_local.take()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take_failed_cached(&mut self) -> Option<(String, usize, String)> {
        self.failed_cached.take()
    }

    pub(crate) fn error_message(&self) -> Option<&str> {
        self.error.as_deref().map(|reason| {
            if crate::playable::is_device_error(reason) {
                crate::t!("player.output_unavailable")
            } else {
                reason
            }
        })
    }
    pub fn retry_position(&self) -> f64 {
        self.retry_target.unwrap_or_else(|| self.position())
    }

    pub fn is_transitioning(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.pending_transition.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    pub fn book(&self) -> Option<&Book> {
        self.active.as_ref().map(|active| &active.book)
    }

    pub fn position(&self) -> f64 {
        self.active.as_ref().map_or(0.0, |active| active.position)
    }

    pub(crate) fn last_clock(&self) -> f64 {
        self.clock
    }

    pub(crate) fn take_listened(&mut self, now: f64) -> f64 {
        self.sync_clock();
        let playing = self.is_playing();
        let rate = self.rate;
        let Some(active) = &mut self.active else {
            return 0.0;
        };
        if now.is_finite() {
            active.listen.commit(now, active.position, rate, playing);
        }
        std::mem::take(&mut active.listen.pending_secs)
    }

    pub fn is_playing(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| matches!(active.transport, Transport::Playing { .. }))
    }

    pub fn is_remote(&self) -> bool {
        matches!(
            self.active.as_ref().map(|a| &a.source),
            Some(Source::Remote { .. })
        )
    }

    pub fn is_standby(&self) -> bool {
        matches!(
            self.active.as_ref().map(|a| &a.source),
            Some(Source::Standby)
        )
    }

    pub fn take_remote_commands(&mut self) -> Vec<RemoteCommand> {
        std::mem::take(&mut self.remote_commands)
    }

    pub fn load_standby(&mut self, book: Book, position: f64, now: f64) {
        let position = position.clamp(0.0, book.duration.max(0.0));
        self.remote_commands.clear();
        self.activate(book, Source::Standby, position, now, false);
    }

    pub(crate) fn audio_started(&self) -> bool {
        self.is_playing()
            && !self.is_transitioning()
            && self.error.is_none()
            && self.active.as_ref().is_some_and(|a| {
                a.source
                    .player()
                    .is_none_or(|p| matches!(p.state(), PlayerState::Playing))
            })
    }
    pub(crate) fn clock_deadline(&self) -> Option<f64> {
        match self.active.as_ref()?.timer {
            Timer::Minutes { due, .. } => Some(due),
            _ => None,
        }
    }

    pub fn sleep_timer(&self) -> SleepTimer {
        match self.active.as_ref().map(|active| &active.timer) {
            Some(Timer::Minutes { minutes, .. }) => SleepTimer::Minutes(*minutes),
            Some(Timer::Chapters { count, .. }) => SleepTimer::EndOfChapters(*count),
            Some(Timer::Book { .. }) => SleepTimer::EndOfBook,
            _ => SleepTimer::Off,
        }
    }

    /// Time left on the running timer at the player's latest clock reading: wall time for a
    /// duration, playing time at the current rate for chapter and book ends.
    pub fn sleep_timer_remaining(&self) -> Option<f64> {
        let active = self.active.as_ref()?;
        match active.timer {
            Timer::Off => None,
            Timer::Minutes { due, .. } => Some((due - self.clock).max(0.0)),
            Timer::Chapters { end, .. } | Timer::Book { end } => {
                Some(((end - active.position).max(0.0)) / f64::from(self.rate.max(0.1)))
            }
        }
    }

    pub fn chapter_count(&self) -> usize {
        self.active
            .as_ref()
            .map_or(0, |active| active.book.chapters.len())
    }

    pub fn can_prev_chapter(&self) -> bool {
        self.chapter_count() > 0
    }

    pub fn can_next_chapter(&self) -> bool {
        let count = self.chapter_count();
        count > 0 && self.chapter_index().is_none_or(|i| i + 1 < count)
    }

    pub fn track_count(&self) -> usize {
        match self.active.as_ref().map(|active| &active.source) {
            Some(Source::Live { session, .. }) => session.audio_tracks.len(),
            Some(Source::Remote { tracks, .. } | Source::PublicStream { tracks, .. }) => {
                tracks.len()
            }
            Some(Source::Local { tracks, .. }) => tracks.len(),
            _ => 0,
        }
    }

    pub fn track_index(&self) -> Option<usize> {
        let active = self.active.as_ref()?;
        match &active.source {
            Source::Live { session, .. } if !session.audio_tracks.is_empty() => {
                Some(track_at(session, active.position))
            }
            Source::Remote { tracks, .. } | Source::PublicStream { tracks, .. }
                if !tracks.is_empty() =>
            {
                Some(track_at_list(tracks, active.position))
            }
            Source::Local { tracks, .. } if !tracks.is_empty() => {
                Some(local_track_at(tracks, active.position))
            }
            _ => None,
        }
    }

    pub fn track_bounds(&self) -> Option<(f64, f64)> {
        let active = self.active.as_ref()?;
        match &active.source {
            Source::Live {
                session:
                    PlaySession {
                        audio_tracks: tracks,
                        ..
                    },
                ..
            }
            | Source::Remote { tracks, .. }
            | Source::PublicStream { tracks, .. } => {
                let idx = track_at_list(tracks, active.position);
                let t = tracks.get(idx)?;
                let end = if t.duration > 0.0 {
                    t.start_offset + t.duration
                } else {
                    tracks
                        .get(idx + 1)
                        .map_or(active.book.duration, |next| next.start_offset)
                };
                Some((t.start_offset, end.max(t.start_offset)))
            }
            Source::Local { tracks, .. } => {
                let idx = local_track_at(tracks, active.position);
                let t = tracks.get(idx)?;
                let end = if t.duration > 0.0 {
                    t.start_offset + t.duration
                } else {
                    tracks
                        .get(idx + 1)
                        .map_or(active.book.duration, |next| next.start_offset)
                };
                Some((t.start_offset, end.max(t.start_offset)))
            }
            Source::Standby | Source::Demo => None,
        }
    }

    pub fn track_start(&self, index: usize) -> Option<f64> {
        let active = self.active.as_ref()?;
        match &active.source {
            Source::Remote { tracks, .. } | Source::PublicStream { tracks, .. } => {
                tracks.get(index).map(|track| track.start_offset)
            }
            Source::Live { session, .. } => session
                .audio_tracks
                .get(index)
                .map(|track| track.start_offset),
            Source::Local { tracks, .. } => tracks.get(index).map(|track| track.start_offset),
            Source::Standby | Source::Demo => None,
        }
    }

    pub fn can_prev_track(&self) -> bool {
        if self.track_count() <= 1 {
            return false;
        }
        self.track_index().is_some_and(|idx| {
            idx > 0
                || self
                    .track_bounds()
                    .is_some_and(|(start, _)| self.position() > start + 0.5)
        })
    }

    pub fn can_next_track(&self) -> bool {
        let count = self.track_count();
        count > 1 && self.track_index().is_some_and(|idx| idx + 1 < count)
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
        Some((ch.start, ch.end))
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

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn active_track(&self) -> Option<(&str, usize)> {
        let active = self.active.as_ref()?;
        let track = match &active.source {
            Source::Demo
            | Source::Standby
            | Source::Remote { .. }
            | Source::PublicStream { .. } => return None,
            Source::Live { track, .. } | Source::Local { track, .. } => *track,
        };
        Some((&active.book.id, track))
    }

    /// Moves the playing stream onto its just-downloaded file at the same position, so the
    /// rest of the track no longer depends on the network. Returns whether it switched.
    pub fn adopt_cached(&mut self, book_id: &str, track_index: usize) -> bool {
        self.sync_clock();
        let Some(active) = &self.active else {
            return false;
        };
        let Source::Live { session, track, .. } = &active.source else {
            return false;
        };
        if active.book.id != book_id || *track != track_index {
            return false;
        }
        if !self.files.matches_session(book_id, &session.audio_tracks) {
            return false;
        }
        let Some(track_meta) = session.audio_tracks.get(track_index) else {
            return false;
        };
        let Some(path) = self.files.cached_track(book_id, track_index) else {
            return false;
        };
        let offset = track_meta.start_offset;
        let playing = self.is_playing();
        let position = self.position();
        let Ok(replacement) =
            self.open_local_path(&path.to_string_lossy(), (position - offset).max(0.0))
        else {
            return false;
        };
        if playing {
            replacement.play();
        }
        if let Some(Active {
            source: Source::Live { player, .. },
            ..
        }) = &mut self.active
        {
            *player = replacement;
        }
        self.publish_status();
        true
    }

    pub fn just_finished(&self) -> bool {
        self.active.as_ref().is_some_and(|a| {
            !self.is_playing() && a.book.duration > 0.0 && a.position >= a.book.duration
        })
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
        self.play_book_with_auto(book, client, session, position, now, true)
    }

    pub(crate) fn play_book_with_auto(
        &mut self,
        book: Book,
        client: Client,
        session: PlaySession,
        position: Option<f64>,
        now: f64,
        play: bool,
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
            play,
        );
        Ok(())
    }

    /// Plays an unauthenticated public share or RSS stream without any account Authorization header.
    pub fn play_public_stream(
        &mut self,
        book: Book,
        tracks: Vec<AudioTrack>,
        cookie: Option<String>,
        position: Option<f64>,
        now: f64,
    ) -> Result<(), crate::api::Error> {
        if tracks.is_empty() {
            return Err(crate::api::Error::from(
                "This stream has no playable audio tracks.".to_owned(),
            ));
        }
        let position = position
            .unwrap_or_else(|| resume_position(&book))
            .clamp(0.0, book.duration.max(0.0));
        let track = track_at_list(&tracks, position);
        let player = self.open_public_track(&tracks[track], cookie.as_deref(), position)?;
        self.activate(
            book,
            Source::PublicStream {
                tracks,
                cookie,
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
        self.play_local_book_with_auto(
            book,
            tracks,
            resolved_path,
            track_index,
            position,
            now,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn play_local_book_with_auto(
        &mut self,
        book: Book,
        tracks: Vec<LocalTrack>,
        resolved_path: String,
        track_index: usize,
        position: Option<f64>,
        now: f64,
        play: bool,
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
            play,
        );
        self.maybe_prefetch_next_local();
        Ok(())
    }

    fn activate(&mut self, book: Book, source: Source, position: f64, now: f64, play: bool) {
        self.cancel_pending_transition();
        self.cancel_prefetch();
        self.clock = now;
        self.error = None;
        self.failed_track = None;
        self.failed_local = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.cached_stream_retried = None;
        }
        self.retry_target = None;
        // A clock timer belongs to the listener, not to one book, so it survives the queue
        // moving on; chapter and book timers end with their book.
        let (timer, artwork) = match self.active.take() {
            Some(previous) => (
                match previous.timer {
                    timer @ Timer::Minutes { .. } => timer,
                    _ => Timer::Off,
                },
                // The same book keeps its artwork while its source changes.
                if previous.book.id == book.id {
                    previous.artwork
                } else {
                    None
                },
            ),
            None => (Timer::Off, None),
        };
        self.active = Some(Active {
            book,
            source,
            position,
            transport: Transport::Paused,
            timer,
            artwork,
            last_chapter: None,
            listen: ListenTracker::default(),
        });
        if play {
            self.play(now);
        }
        self.apply_volume();
        self.publish_metadata();
        self.sync_motion_listener();
        self.sync_watchdog();
    }

    /// Keeps a background thread asking for polls while playback runs: a locked screen draws
    /// no frames, so without it timers, chapter changes and progress checkpoints would only
    /// happen once the screen is unlocked. The thread ends when playback pauses.
    pub(super) fn sync_watchdog(&mut self) {
        if !self.is_playing() {
            self.watchdog = None;
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let interval = match self.active.as_ref().map(|a| a.timer) {
                Some(Timer::Off) | None => CHECKPOINT_INTERVAL_MS,
                Some(_) => {
                    let fading_soon = self.sleep_settings.fade_out
                        && self
                            .sleep_timer_remaining()
                            .is_some_and(|rem| rem <= SLEEP_FADE_SECS + 1.0);
                    if fading_soon {
                        FADE_INTERVAL_MS
                    } else {
                        TIMER_INTERVAL_MS
                    }
                }
            };
            if let Some(clock) = &self.watchdog {
                clock.store(interval, Ordering::Relaxed);
            } else if let Some(wake) = self.wake.clone() {
                let clock = Arc::new(AtomicU64::new(interval));
                let alive = Arc::downgrade(&clock);
                let spawned = std::thread::Builder::new()
                    .name("playback-clock".into())
                    .spawn(move || {
                        loop {
                            let Some(clock) = alive.upgrade() else { break };
                            let wait = Duration::from_millis(clock.load(Ordering::Relaxed));
                            drop(clock);
                            std::thread::sleep(wait);
                            if alive.strong_count() == 0 {
                                break;
                            }
                            wake();
                        }
                    });
                if spawned.is_ok() {
                    self.watchdog = Some(clock);
                }
            }
        }
    }

    /// Whether the background clock thread is polling.
    pub fn background_clock_running(&self) -> bool {
        self.watchdog.is_some()
    }

    /// Stores the position the backend reports now, so relative seeks, source hand-offs and
    /// chapter lookups start from what is audible instead of from the last poll.
    pub fn sync_clock(&mut self) {
        if let Some(active) = &self.active {
            let position = live_position(active);
            if let Some(active) = &mut self.active {
                active.position = position;
            }
        }
    }

    pub fn stop(&mut self) {
        self.cancel_pending_transition();
        self.cancel_prefetch();
        self.remote_commands.clear();
        self.active = None;
        self.error = None;
        self.failed_track = None;
        self.failed_local = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.failed_cached = None;
            self.cached_stream_retried = None;
        }
        self.retry_target = None;
        self.watchdog = None;
        self.focus = FocusPhase::Idle;
        self.pending_focus_play = false;
        self.controls.stop();
        self.apply_volume();
        self.sync_motion_listener();
    }

    pub fn toggle_play(&mut self, now: f64) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play(now);
        }
    }

    pub fn retry(&mut self, now: f64) {
        if self.active.is_none() || (!self.is_remote() && !self.acquire_focus_for_play()) {
            return;
        }
        self.clock = now;
        let target = self.retry_position();
        self.error = None;
        self.failed_track = None;
        self.failed_local = None;
        self.retry_target = None;
        self.seek_or_reopen(target, true, true, now);
    }

    pub fn set_error_paused(&mut self, error: String, retry_target: Option<f64>) {
        self.cancel_pending_transition();
        self.error = Some(error);
        if retry_target.is_some() {
            self.retry_target = retry_target;
        }
        self.pause_transport_only();
    }
    pub fn play(&mut self, now: f64) {
        if self.is_playing() || self.active.is_none() {
            return;
        }
        self.clock = now;
        if self.error.is_some()
            || self.retry_target.is_some()
            || self.active.as_ref().is_some_and(|a| {
                a.source
                    .player()
                    .is_some_and(|p| matches!(p.state(), PlayerState::Failed(_)))
            })
        {
            self.retry(now);
            return;
        }
        if !self.is_remote() && !self.acquire_focus_for_play() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = &mut self.pending_transition {
            pending.want_play = true;
            self.start_transport(now);
            return;
        }
        if self
            .book()
            .is_some_and(|book| book.duration > 0.0 && self.position() >= book.duration)
        {
            self.seek_or_reopen(0.0, false, true, now);
            if self.error.is_some() || self.is_transitioning() {
                return;
            }
        }
        let rate = self.rate;
        if let Some(active) = &mut self.active {
            if active.listen.anchor.is_some() {
                active.listen.commit(now, active.position, rate, false);
            }
            if let Some(player) = active.source.player() {
                player.play();
            } else if matches!(active.source, Source::Remote { .. }) {
                self.remote_commands.push(RemoteCommand::Play);
            }
            active.transport = Transport::Playing { clock: now };
            if now.is_finite() {
                active.listen.banked_wall = 0.0;
                active.listen.anchor = Some((now, active.position));
            }
        }
        self.publish_status();
        self.sync_watchdog();
        self.apply_volume();
        self.sync_motion_listener();
    }

    pub fn pause(&mut self) {
        self.controls.cancel_resume();
        self.pending_focus_play = false;
        self.focus = match self.focus {
            FocusPhase::TransientLoss { .. } => FocusPhase::TransientLoss {
                resume_on_gain: false,
            },
            FocusPhase::Ducked => FocusPhase::Ducked,
            FocusPhase::Denied => FocusPhase::Denied,
            FocusPhase::Granted | FocusPhase::Idle | FocusPhase::WaitingForGrant => {
                FocusPhase::Idle
            }
        };
        self.pause_transport_only();
    }

    pub(super) fn pause_preserving_transient(&mut self) {
        self.pause_transport_only();
    }

    pub(super) fn pause_transport_only(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = &mut self.pending_transition {
            pending.want_play = false;
        }
        let rate = self.rate;
        if let Some(active) = &mut self.active {
            if let Some(player) = active.source.player() {
                if !player.is_seeking() && matches!(player.state(), PlayerState::Playing) {
                    active.position = track_position(&active.source)
                        .unwrap_or(active.position)
                        .min(active.book.duration.max(active.position));
                }
                player.pause();
            } else if matches!(active.source, Source::Remote { .. }) {
                self.remote_commands.push(RemoteCommand::Pause);
            }
            if matches!(active.transport, Transport::Playing { .. }) {
                active.listen.bank(active.position, rate);
            }
            active.transport = Transport::Paused;
            self.publish_status();
            self.sync_watchdog();
            self.apply_volume();
            self.sync_motion_listener();
        }
    }

    fn start_transport(&mut self, now: f64) {
        let rate = self.rate;
        if let Some(active) = &mut self.active {
            if active.listen.anchor.is_some() {
                active.listen.commit(now, active.position, rate, false);
            }
            active.transport = Transport::Playing { clock: now };
            if now.is_finite() {
                active.listen.banked_wall = 0.0;
                active.listen.anchor = Some((now, active.position));
            }
        }
        self.publish_status();
        self.sync_watchdog();
        self.apply_volume();
        self.sync_motion_listener();
    }
    fn fail_transition(&mut self, reason: String, target: f64, failed_local: Option<FailedLocal>) {
        self.cancel_pending_transition();
        self.error = Some(reason);
        self.retry_target = Some(target);
        self.failed_local = failed_local;
        self.pause_transport_only();
    }

    fn cancel_pending_transition(&mut self) {
        self.transition_seq = self.transition_seq.wrapping_add(1);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = self.pending_transition.take() {
            pending.cancel.store(true, Ordering::Release);
            if let Some(prefetch) = &pending.joined_prefetch {
                prefetch.cancel.store(true, Ordering::Release);
            }
        }
    }

    fn cancel_prefetch(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(prefetch) = self.prefetch.take() {
            prefetch.cancel.store(true, Ordering::Release);
        }
    }

    fn maybe_prefetch_next_local(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(active) = &self.active else { return };
            let Source::Local { tracks, track, .. } = &active.source else {
                return;
            };
            let next_idx = *track + 1;
            let Some(next_track) = tracks.get(next_idx).cloned() else {
                return;
            };
            if next_track.file_handle().path().is_some() {
                return;
            }
            let book_id = active.book.id.clone();
            if self.prefetch.as_ref().is_some_and(|p| {
                p.book_id == book_id && p.track_index == next_idx && !p.has_finished_error()
            }) {
                return;
            }
            self.cancel_prefetch();
            self.prefetch = local::PrefetchTask::spawn(book_id, next_idx, next_track);
        }
    }

    pub fn seek(&mut self, position: f64) {
        let want_play = self.is_playing();
        let now = self.clock;
        self.seek_or_reopen(position, false, want_play, now);
    }

    fn seek_or_reopen(&mut self, position: f64, force_reopen: bool, want_play: bool, now: f64) {
        self.sync_clock();
        if !position.is_finite() {
            return;
        }
        self.error = None;
        self.failed_track = None;
        self.failed_local = None;
        self.retry_target = None;
        let Some(active) = &self.active else { return };
        let position = position.clamp(0.0, active.book.duration.max(0.0));
        let previous_chapter = self.chapter_index();
        enum NextAction {
            Done,
            OpenLive(String, Client, PlaySession, usize),
            Swap(usize, Player),
            AsyncLocal(usize),
            Failed(String, Option<FailedLocal>),
        }
        let action = match &active.source {
            Source::Live {
                client,
                session,
                track,
                player,
            } => {
                let next = track_at(session, position);
                let need_open = next != *track
                    || force_reopen
                    || matches!(player.state(), PlayerState::Failed(_));
                if !need_open {
                    player.seek((position - session.audio_tracks[next].start_offset).max(0.0));
                    NextAction::Done
                } else {
                    NextAction::OpenLive(
                        active.book.id.clone(),
                        client.clone(),
                        session.clone(),
                        next,
                    )
                }
            }
            Source::Local {
                tracks,
                track,
                player,
            } => {
                let next = local_track_at(tracks, position);
                let same_track = next == *track
                    && !force_reopen
                    && !matches!(player.state(), PlayerState::Failed(_));
                #[cfg(not(target_arch = "wasm32"))]
                let same_pending = self
                    .pending_transition
                    .as_ref()
                    .is_some_and(|p| p.target_track == next && !force_reopen);
                #[cfg(target_arch = "wasm32")]
                let same_pending = false;
                if same_pending {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(pending) = &mut self.pending_transition {
                        pending.target_position = position;
                        pending.want_play = want_play;
                    }
                    return;
                } else if same_track {
                    player.seek((position - tracks[next].start_offset).max(0.0));
                    if want_play && !self.is_playing() {
                        player.play();
                    }
                    NextAction::Done
                } else if tracks[next].file_handle().path().is_none() {
                    NextAction::AsyncLocal(next)
                } else {
                    let target_track = tracks[next].clone();
                    match self.open_local_track(&target_track, position) {
                        Ok(player) => NextAction::Swap(next, player),
                        Err(error) => {
                            let failed = FailedLocal {
                                track: target_track,
                                track_index: next,
                                position,
                                reason: error.clone(),
                            };
                            NextAction::Failed(error, Some(failed))
                        }
                    }
                }
            }
            Source::PublicStream {
                tracks,
                cookie,
                track,
                player,
            } => {
                let next = track_at_list(tracks, position);
                let need_open = next != *track
                    || force_reopen
                    || matches!(player.state(), PlayerState::Failed(_));
                if !need_open {
                    player.seek((position - tracks[next].start_offset).max(0.0));
                    NextAction::Done
                } else {
                    let target_track = tracks[next].clone();
                    let cookie = cookie.clone();
                    match self.open_public_track(&target_track, cookie.as_deref(), position) {
                        Ok(player) => NextAction::Swap(next, player),
                        Err(error) => NextAction::Failed(error.to_string(), None),
                    }
                }
            }
            Source::Remote { tracks, track } => {
                let next = track_at_list(tracks, position);
                let rel = (position - tracks[next].start_offset).max(0.0);
                self.remote_commands.push(if next != *track {
                    RemoteCommand::SwitchTrack {
                        track_index: next,
                        track_position: rel,
                        book_position: position,
                        playing: want_play,
                    }
                } else {
                    RemoteCommand::Seek {
                        track_index: next,
                        track_position: rel,
                        book_position: position,
                    }
                });
                NextAction::Done
            }
            Source::Standby | Source::Demo => NextAction::Done,
        };
        match action {
            NextAction::OpenLive(book_id, client, session, next) => {
                self.cancel_pending_transition();
                match self.open_track(&book_id, &client, &session, next, position) {
                    Ok(replacement) => {
                        self.apply_track_swap(
                            next,
                            replacement,
                            position,
                            want_play,
                            previous_chapter,
                            now,
                        );
                    }
                    Err(error) => {
                        self.fail_transition(error.to_string(), position, None);
                    }
                }
                return;
            }
            NextAction::Failed(reason, failed_local) => {
                self.fail_transition(reason, position, failed_local);
                return;
            }
            NextAction::AsyncLocal(next) => {
                self.start_async_local_transition(next, position, want_play, now);
                return;
            }
            NextAction::Swap(next, replacement) => {
                self.cancel_pending_transition();
                self.apply_track_swap(
                    next,
                    replacement,
                    position,
                    want_play,
                    previous_chapter,
                    now,
                );
                return;
            }
            NextAction::Done => {
                self.cancel_pending_transition();
            }
        }
        let Some(active) = self.active.as_mut() else {
            return;
        };
        if let Source::Remote { tracks, track } = &mut active.source {
            *track = track_at_list(tracks, position);
        }
        if want_play {
            active.listen.bank(active.position, self.rate);
            if let Some((_, last_pos)) = &mut active.listen.anchor {
                *last_pos = position;
            }
        }
        active.position = position;
        if want_play && !self.is_playing() {
            self.start_transport(now);
        }
        if self.chapter_index() != previous_chapter {
            self.publish_metadata();
        }
        self.publish_status();
    }

    fn apply_track_swap(
        &mut self,
        next: usize,
        replacement: Player,
        position: f64,
        want_play: bool,
        previous_chapter: Option<usize>,
        now: f64,
    ) {
        let was_playing = self.is_playing();
        let rate = self.rate;
        let Some(active) = self.active.as_mut() else {
            return;
        };
        if want_play {
            replacement.play();
        } else {
            replacement.pause();
        }
        match &mut active.source {
            Source::Live { track, player, .. }
            | Source::PublicStream { track, player, .. }
            | Source::Local { track, player, .. } => {
                *track = next;
                *player = replacement;
            }
            Source::Remote { .. } | Source::Standby | Source::Demo => unreachable!(),
        }
        if want_play {
            active.listen.bank(active.position, rate);
            if let Some((_, last_pos)) = &mut active.listen.anchor {
                *last_pos = position;
            } else if now.is_finite() {
                active.listen.banked_wall = 0.0;
                active.listen.anchor = Some((now, position));
            }
            active.transport = Transport::Playing { clock: now };
        } else {
            active.transport = Transport::Paused;
        }
        active.position = position;
        self.maybe_prefetch_next_local();
        if self.chapter_index() != previous_chapter {
            self.publish_metadata();
        }
        if was_playing != want_play {
            self.sync_watchdog();
            self.apply_volume();
            self.sync_motion_listener();
        }
        self.publish_status();
    }

    fn start_async_local_transition(
        &mut self,
        next: usize,
        position: f64,
        want_play: bool,
        now: f64,
    ) {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (next, want_play, now);
            self.fail_transition(
                "Local audio playback is not available in the browser.".into(),
                position,
                None,
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let previous_chapter = self.chapter_index();
            let (book_id, target_track) = {
                let Some(active) = &self.active else { return };
                let Source::Local { tracks, .. } = &active.source else {
                    return;
                };
                (active.book.id.clone(), tracks[next].clone())
            };
            let ready_prefetched = self
                .prefetch
                .as_ref()
                .filter(|p| p.book_id == book_id && p.track_index == next)
                .and_then(|p| p.try_ready_path());
            if let Some(path) = ready_prefetched {
                self.cancel_pending_transition();
                self.prefetch = None;
                let offset = target_track.start_offset;
                match self.open_local_path(&path, (position - offset).max(0.0)) {
                    Ok(replacement) => {
                        self.apply_track_swap(
                            next,
                            replacement,
                            position,
                            want_play,
                            previous_chapter,
                            now,
                        );
                    }
                    Err(err) => {
                        let failed = FailedLocal {
                            track: target_track,
                            track_index: next,
                            position,
                            reason: err.clone(),
                        };
                        self.fail_transition(err, position, Some(failed));
                    }
                }
                return;
            }
            self.cancel_pending_transition();
            if let Some(active) = &self.active
                && let Some(player) = active.source.player()
            {
                player.pause();
            }
            let joined_prefetch = self.prefetch.take().filter(|p| {
                p.book_id == book_id && p.track_index == next && !p.has_finished_error()
            });
            let seq = self.transition_seq;
            match local::spawn_local_transition(
                seq,
                next,
                position,
                want_play,
                target_track.clone(),
                joined_prefetch,
                self.wake.clone(),
            ) {
                Ok(pending) => {
                    self.pending_transition = Some(pending);
                    if want_play && !self.is_playing() {
                        self.start_transport(now);
                    }
                }
                Err(err) => {
                    let failed = FailedLocal {
                        track: target_track,
                        track_index: next,
                        position,
                        reason: err.clone(),
                    };
                    self.fail_transition(err, position, Some(failed));
                }
            }
        }
    }

    fn effective_position(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = &self.pending_transition {
            return pending.target_position;
        }
        self.position()
    }

    fn effective_track_index(&self) -> Option<usize> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = &self.pending_transition {
            return Some(pending.target_track);
        }
        self.track_index()
    }

    fn effective_chapter_index(&self) -> Option<usize> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pending) = &self.pending_transition {
            return self
                .active
                .as_ref()
                .and_then(|active| active.book.chapter_at(pending.target_position));
        }
        self.chapter_index()
    }

    pub fn skip_back(&mut self) {
        self.sync_clock();
        self.seek(self.effective_position() - f64::from(self.skip.0));
    }

    pub fn skip_forward(&mut self) {
        self.sync_clock();
        self.seek(self.effective_position() + f64::from(self.skip.1));
    }

    pub fn set_skip(&mut self, skip: (u32, u32)) {
        self.skip = skip;
        self.controls
            .set_skip_intervals(f64::from(skip.0), f64::from(skip.1));
    }

    pub fn set_rate(&mut self, rate: f32) {
        let rate = normalize_rate(rate);
        if self.is_playing() {
            self.sync_clock();
            let old_rate = self.rate;
            if let Some(active) = &mut self.active {
                active.listen.bank(active.position, old_rate);
            }
        }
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

    pub fn prev_chapter(&mut self) {
        self.sync_clock();
        let idx = self
            .effective_chapter_index()
            .unwrap_or(0)
            .saturating_sub(1);
        self.jump_to_chapter(idx);
    }

    pub fn next_chapter(&mut self) {
        self.sync_clock();
        let next = self.effective_chapter_index().map_or(0, |i| i + 1);
        self.jump_to_chapter(next);
    }

    pub fn jump_to_track(&mut self, index: usize) {
        self.sync_clock();
        if let Some(start) = self.track_start(index) {
            self.seek(start);
        }
    }

    pub fn prev_track(&mut self) {
        self.sync_clock();
        if let Some(idx) = self.effective_track_index() {
            self.jump_to_track(idx.saturating_sub(1));
        }
    }

    pub fn next_track(&mut self) {
        self.sync_clock();
        if let Some(idx) = self.effective_track_index()
            && idx + 1 < self.track_count()
        {
            self.jump_to_track(idx + 1);
        }
    }

    pub fn set_sleep_timer(&mut self, timer: SleepTimer, now: f64) {
        self.clock = now;
        self.sync_clock();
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
                        let target_idx = (start_idx + (count as usize).saturating_sub(1))
                            .min(active.book.chapters.len() - 1);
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
        self.apply_volume();
        self.sync_motion_listener();
    }

    pub fn add_bookmark(
        &self,
        title: impl Into<String>,
        note: impl Into<String>,
    ) -> Option<Bookmark> {
        let book = self.book()?;
        Some(Bookmark {
            id: String::new(),
            library_item_id: book.id.clone(),
            time: self.active.as_ref().map_or(0.0, live_position),
            title: title.into(),
            note: note.into(),
        })
    }

    pub fn set_artwork(&mut self, id: &str, bytes: &[u8]) {
        if let Some(active) = &mut self.active
            && active.book.id == id
            && active.artwork.as_deref() != Some(bytes)
        {
            active.artwork = Some(bytes.to_vec());
            self.publish_metadata();
        }
    }

    /// The id of the active book while it has no artwork yet.
    pub fn missing_artwork(&self) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|active| active.artwork.is_none())
            .map(|active| active.book.id.as_str())
    }

    /// When the next poll is due. Seconds only matter on a visible screen; with the window
    /// hidden the background clock thread carries playback, so only a timer asks for a frame.
    pub fn next_wake(&self, now: f64, visible: bool) -> Option<f64> {
        let active = self.active.as_ref()?;
        let timer = match active.timer {
            Timer::Minutes { due, .. } => {
                if self.sleep_settings.fade_out && self.is_playing() {
                    let fade_start = due - SLEEP_FADE_SECS;
                    if now >= fade_start {
                        Some((now + 0.2).min(due))
                    } else {
                        Some(fade_start)
                    }
                } else {
                    Some(due)
                }
            }
            Timer::Chapters { .. } | Timer::Book { .. }
                if self.sleep_settings.fade_out && self.is_playing() =>
            {
                self.sleep_timer_remaining().map(|rem| {
                    if rem <= SLEEP_FADE_SECS {
                        now + 0.2
                    } else {
                        now + (rem - SLEEP_FADE_SECS)
                    }
                })
            }
            _ => None,
        };
        if !self.is_playing()
            || (!visible && self.watchdog.is_some())
            || self.is_transitioning()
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

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_pending_transition(&mut self, now: f64) -> bool {
        let ready = {
            let Some(pending) = &self.pending_transition else {
                return false;
            };
            pending
                .slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        };
        let Some(result) = ready else {
            return false;
        };
        let Some(pending) = self.pending_transition.take() else {
            return false;
        };
        if result.seq != pending.seq || result.seq != self.transition_seq {
            return false;
        }
        let target_pos = pending.target_position;
        let target_track = pending.target_track;
        let want_play = pending.want_play;
        let previous_chapter = self.chapter_index();
        let track_meta = {
            let Some(active) = &self.active else {
                return false;
            };
            let Source::Local { tracks, .. } = &active.source else {
                return false;
            };
            tracks.get(target_track).cloned()
        };
        let Some(track_meta) = track_meta else {
            return false;
        };
        match result.outcome {
            Ok(path) => {
                let offset = track_meta.start_offset;
                match self.open_local_path(&path, (target_pos - offset).max(0.0)) {
                    Ok(replacement) => {
                        self.apply_track_swap(
                            target_track,
                            replacement,
                            target_pos,
                            want_play,
                            previous_chapter,
                            now,
                        );
                        true
                    }
                    Err(err) => {
                        let failed = FailedLocal {
                            track: track_meta,
                            track_index: target_track,
                            position: target_pos,
                            reason: err.clone(),
                        };
                        self.fail_transition(err, target_pos, Some(failed));
                        true
                    }
                }
            }
            Err(err) if err == "cancelled" => false,
            Err(err) => {
                let failed = FailedLocal {
                    track: track_meta,
                    track_index: target_track,
                    position: target_pos,
                    reason: err.clone(),
                };
                self.fail_transition(err, target_pos, Some(failed));
                true
            }
        }
    }

    pub fn poll_tick(&mut self, now: f64) -> Tick {
        self.clock = now;
        let before = (
            self.is_playing(),
            self.sleep_timer(),
            self.chapter_index(),
            self.is_fading(),
            self.motion_capability(),
        );
        let second = self.position().floor();
        let previous_error = self.error.is_some();
        let awaiting_focus = matches!(
            self.focus,
            FocusPhase::WaitingForGrant
                | FocusPhase::TransientLoss {
                    resume_on_gain: true
                }
        );
        let sought = self.apply_media_actions(now);
        if self.motion.poll_platform(now) {
            self.reset_sleep_timer_by_shake(now);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let transition_settled = self.poll_pending_transition(now);
        #[cfg(target_arch = "wasm32")]
        let transition_settled = false;
        let transitioning = self.is_transitioning();
        let Some(active) = &mut self.active else {
            return Tick::default();
        };
        let mut track_end = None;
        let mut failed_live = None;
        let mut failed_public = None;
        let mut failed_local = None;
        let mut pause_ready = false;
        if !transitioning && let Transport::Playing { clock } = &mut active.transport {
            match &active.source {
                Source::Demo => {
                    active.position = (active.position
                        + (now - *clock).max(0.0) * f64::from(self.rate))
                    .min(active.book.duration);
                    *clock = now;
                }
                Source::Standby => {}
                Source::Remote { tracks, track, .. } => {
                    let limit = tracks
                        .get(*track + 1)
                        .map(|t| t.start_offset)
                        .unwrap_or(active.book.duration);
                    let cap = if limit > 0.05 { limit - 0.05 } else { limit };
                    active.position =
                        (active.position + (now - *clock).max(0.0)).min(cap.max(active.position));
                    *clock = now;
                }
                Source::Live {
                    player,
                    session,
                    track,
                    ..
                } => {
                    let next_offset = session.audio_tracks.get(*track + 1).map(|t| t.start_offset);
                    match poll_player(
                        player,
                        &active.source,
                        active.position,
                        active.book.duration,
                        next_offset,
                    ) {
                        PollOutcome::Position(pos) => active.position = pos,
                        PollOutcome::Ended(next) => track_end = Some(next),
                        PollOutcome::PauseReady => pause_ready = true,
                        PollOutcome::Failed(msg) => failed_live = Some((*track, msg)),
                        PollOutcome::None => {}
                    }
                }
                Source::PublicStream {
                    player,
                    tracks,
                    track,
                    ..
                } => {
                    let next_offset = tracks.get(*track + 1).map(|t| t.start_offset);
                    match poll_player(
                        player,
                        &active.source,
                        active.position,
                        active.book.duration,
                        next_offset,
                    ) {
                        PollOutcome::Position(pos) => active.position = pos,
                        PollOutcome::Ended(next) => track_end = Some(next),
                        PollOutcome::PauseReady => pause_ready = true,
                        PollOutcome::Failed(msg) => failed_public = Some(msg),
                        PollOutcome::None => {}
                    }
                }
                Source::Local {
                    player,
                    tracks,
                    track,
                } => {
                    let next_offset = tracks.get(*track + 1).map(|t| t.start_offset);
                    match poll_player(
                        player,
                        &active.source,
                        active.position,
                        active.book.duration,
                        next_offset,
                    ) {
                        PollOutcome::Position(pos) => active.position = pos,
                        PollOutcome::Ended(next) => track_end = Some(next),
                        PollOutcome::PauseReady => pause_ready = true,
                        PollOutcome::Failed(msg) => {
                            failed_local = Some((tracks[*track].clone(), *track, msg));
                        }
                        PollOutcome::None => {}
                    }
                }
            }
        }
        if let Some((track_idx, reason)) = failed_live {
            #[cfg(not(target_arch = "wasm32"))]
            let recovered = self.recover_failed_live_cache(track_idx, &reason);
            #[cfg(target_arch = "wasm32")]
            let recovered = {
                let _ = track_idx;
                false
            };
            if !recovered {
                let pos = self.position();
                self.fail_transition(reason, pos, None);
            }
        } else if let Some(reason) = failed_public {
            let pos = self.position();
            self.fail_transition(reason, pos, None);
        } else if let Some((track, track_idx, reason)) = failed_local {
            let pos = self.position();
            if crate::playable::is_unplayable_reason(&reason) {
                self.failed_track = Some(track.clone());
            }
            self.fail_transition(
                reason.clone(),
                pos,
                Some(FailedLocal {
                    track,
                    track_index: track_idx,
                    position: pos,
                    reason,
                }),
            );
        } else if pause_ready {
            self.pause_transport_only();
        }
        let mut slept = false;
        if let Some(active) = &mut self.active {
            let check_pos = match track_end {
                Some(Some(next)) => next,
                Some(None) => active.book.duration,
                None => active.position,
            };
            let timer_end = match active.timer {
                Timer::Off => false,
                Timer::Minutes { due, .. } => now >= due,
                Timer::Chapters { end, .. } | Timer::Book { end } => check_pos >= end,
            };
            if timer_end {
                if let Timer::Chapters { end, .. } | Timer::Book { end } = active.timer {
                    active.position = end;
                }
                active.timer = Timer::Off;
                slept = self.is_playing();
                let target = self.position();
                self.pause();
                self.seek(target);
            } else if let Some(None) = track_end {
                active.position = active.book.duration;
                if active.book.duration > 0.0 && self.is_playing() {
                    // The decoder is already at EOF. Seeking there can fail on the last packet.
                    self.pause();
                }
            } else if let Some(Some(next)) = track_end {
                let want_play = self.is_playing();
                self.seek_or_reopen(next, false, want_play, now);
            } else if !matches!(active.source, Source::Remote { .. })
                && active.book.duration > 0.0
                && active.position >= active.book.duration
                && self.is_playing()
            {
                let target = self.position();
                self.pause();
                self.seek(target);
            }
        }
        if self
            .active
            .as_ref()
            .is_some_and(|active| active.last_chapter != self.chapter_index())
        {
            self.publish_metadata();
        }
        self.apply_volume();
        self.sync_motion_listener();
        let after = (
            self.is_playing(),
            self.sleep_timer(),
            self.chapter_index(),
            self.is_fading(),
            self.motion_capability(),
        );
        let playing = self.is_playing();
        let rate = self.rate;
        if let Some(active) = &mut self.active
            && now.is_finite()
        {
            active.listen.commit(now, active.position, rate, playing);
        }
        self.sync_watchdog();
        Tick {
            focus_resume: awaiting_focus && self.focus == FocusPhase::Granted,
            sought,
            status: transition_settled || before != after || previous_error != self.error.is_some(),
            second: second != self.position().floor(),
            slept,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn recover_failed_live_cache(&mut self, track_index: usize, reason: &str) -> bool {
        if crate::playable::is_device_error(reason) {
            return false;
        }
        let Some(active) = &self.active else {
            return false;
        };
        let Source::Live {
            client,
            session,
            player,
            ..
        } = &active.source
        else {
            return false;
        };
        if !matches!(player.source(), hobel::MediaSource::File(_)) {
            return false;
        }
        let book_id = active.book.id.clone();
        if self.cached_stream_retried.as_ref() == Some(&(book_id.clone(), track_index)) {
            return false;
        }
        let Some(track_meta) = session.audio_tracks.get(track_index).cloned() else {
            return false;
        };
        let position = active.position;
        let client = client.clone();
        self.cached_stream_retried = Some((book_id.clone(), track_index));
        if let Some((_, path, remove_folder)) = self.files.mark_track_invalid(&book_id, track_index)
        {
            let files = self.files.clone();
            let id = book_id.clone();
            let _ = hobel::task::spawn("openaudible-invalidate-cache", move || {
                files.commit_track_invalidation(&id, path, remove_folder);
            });
        }
        self.failed_cached = Some((book_id, track_index, reason.to_owned()));
        let Ok(replacement) = self.open_stream_track(&client, &track_meta, position) else {
            return false;
        };
        replacement.play();
        if let Some(Active {
            source: Source::Live { player, .. },
            ..
        }) = &mut self.active
        {
            *player = replacement;
        }
        true
    }

    fn open_track(
        &mut self,
        #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] book_id: &str,
        client: &Client,
        session: &PlaySession,
        track_index: usize,
        position: f64,
    ) -> Result<Player, crate::api::Error> {
        let Some(track) = session.audio_tracks.get(track_index) else {
            return Err(crate::api::Error::from(
                "Track index out of range.".to_string(),
            ));
        };
        #[cfg(not(target_arch = "wasm32"))]
        if self.files.matches_session(book_id, &session.audio_tracks)
            && let Some(path) = self.files.cached_track(book_id, track_index)
        {
            match self.open_local_path(
                &path.to_string_lossy(),
                (position - track.start_offset).max(0.0),
            ) {
                Ok(player) => return Ok(player),
                Err(err) => {
                    if let Some((_, file_path, remove_folder)) =
                        self.files.mark_track_invalid(book_id, track_index)
                    {
                        let files = self.files.clone();
                        let id = book_id.to_owned();
                        let _ = hobel::task::spawn("openaudible-invalidate-cache", move || {
                            files.commit_track_invalidation(&id, file_path, remove_folder);
                        });
                    }
                    self.failed_cached = Some((book_id.to_owned(), track_index, err));
                }
            }
        }
        self.open_stream_track(client, track, position)
    }

    fn open_stream_track(
        &self,
        client: &Client,
        track: &AudioTrack,
        position: f64,
    ) -> Result<Player, crate::api::Error> {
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
        player.set_volume(self.volume);
        if position > track.start_offset {
            player.seek(position - track.start_offset);
        }
        Ok(player)
    }

    fn open_public_track(
        &self,
        track: &AudioTrack,
        cookie: Option<&str>,
        position: f64,
    ) -> Result<Player, crate::api::Error> {
        #[cfg(not(target_arch = "wasm32"))]
        let player = {
            let mut request = Player::request(track.content_url.clone());
            if let Some(cookie) = cookie {
                request = request.header("Cookie", cookie);
            }
            request.audio()
        };
        #[cfg(target_arch = "wasm32")]
        let player = {
            let _ = cookie;
            Player::audio(track.content_url.clone())
        };
        if let Some(wake) = &self.wake {
            player.set_waker(wake.clone());
        }
        player.set_rate(self.rate);
        player.set_volume(self.volume);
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
            let meta = std::fs::metadata(path)
                .map_err(|e| format!("Could not open audio file {path}: {e}"))?;
            if !meta.is_file() {
                return Err(format!("Audio path is not a file: {path}"));
            }
            std::fs::File::open(path)
                .map_err(|e| format!("Could not open audio file {path}: {e}"))?;
            let player = Player::audio(hobel::MediaSource::File(PathBuf::from(path)));
            if let Some(wake) = &self.wake {
                player.set_waker(wake.clone());
            }
            player.set_rate(self.rate);
            player.set_volume(self.volume);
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
            Self::Standby | Self::Remote { .. } | Self::Demo => None,
            Self::Live { player, .. }
            | Self::PublicStream { player, .. }
            | Self::Local { player, .. } => Some(player),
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
