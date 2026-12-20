use hobel::{MediaAction, MediaMetadata, MediaPlaybackStatus, Player, PlayerState};

use super::{Active, PlaybackController, Source, Transport};
use crate::api::{AudioTrack, PlaySession};
use crate::model::Book;

pub(super) enum PollOutcome {
    None,
    Position(f64),
    Ended(Option<f64>),
    PauseReady,
    Failed(String),
}

pub(super) fn poll_player(
    player: &Player,
    source: &Source,
    position: f64,
    duration: f64,
    next_offset: Option<f64>,
) -> PollOutcome {
    match player.state() {
        PlayerState::Failed(reason) => {
            eprintln!("open-audible: playback failed: {reason}");
            PollOutcome::Failed(format!("Could not play this audio track ({reason})."))
        }
        PlayerState::Ended => PollOutcome::Ended(next_offset),
        PlayerState::Playing if !player.is_seeking() => {
            let max = duration.max(position);
            let next = track_position(source).unwrap_or(position).clamp(0.0, max);
            PollOutcome::Position(next)
        }
        PlayerState::Ready if !player.is_playing() => PollOutcome::PauseReady,
        _ => PollOutcome::None,
    }
}

/// The position the backend reports right now, without waiting for a poll. A paused, seeking
/// or still loading player has no running clock, so the stored position stands.
pub(super) fn live_position(active: &Active) -> f64 {
    if !matches!(active.transport, Transport::Playing { .. }) {
        return active.position;
    }
    let Some(player) = active.source.player() else {
        return active.position;
    };
    if player.is_seeking() || !matches!(player.state(), PlayerState::Playing) {
        return active.position;
    }
    track_position(&active.source).map_or(active.position, |time| {
        time.clamp(0.0, active.book.duration.max(active.position))
    })
}

/// Wall-clock seconds of listening one poll interval adds: what the audio advanced by at
/// the current rate, never more than the time that passed. A pause, a seek or a suspended
/// process advances the position by something other than elapsed time and adds nothing.
pub(crate) fn listened_secs(elapsed: f64, advance: f64, rate: f32) -> f64 {
    if !(elapsed.is_finite() && advance.is_finite()) || elapsed <= 0.0 || advance <= 0.0 {
        return 0.0;
    }
    let played = advance / f64::from(rate.max(0.1));
    if played > elapsed * 1.25 + 1.0 {
        0.0
    } else {
        played.min(elapsed)
    }
}

/// What media controls show: the book as the title so it stays identifiable, and the author
/// with the chapter after it in the line every surface prints under the title.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fields {
    pub title: String,
    pub artist: String,
    pub album: String,
}

pub(super) fn media_fields(book: &Book, chapter: Option<usize>) -> Fields {
    let chapter = chapter
        .and_then(|index| book.chapters.get(index))
        .map(|chapter| chapter.title.as_str())
        .filter(|title| !title.is_empty() && *title != book.title);
    let artist = [Some(book.author.as_str()), chapter]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    Fields {
        title: book.title.clone(),
        artist,
        album: book.title.clone(),
    }
}

/// Audio focus lifecycle tracked by `PlaybackController`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FocusPhase {
    #[default]
    Idle,
    WaitingForGrant,
    Granted,
    Ducked,
    TransientLoss {
        resume_on_gain: bool,
    },
    Denied,
}

impl PlaybackController {
    pub(super) fn is_ducked(&self) -> bool {
        self.focus == FocusPhase::Ducked
    }

    pub fn focus_epoch(&self) -> u64 {
        self.focus_epoch
    }

    /// Marks that playback is about to start asynchronously and requests audio focus up front.
    /// Returns the focus epoch to check when the async load completes.
    pub fn begin_play_focus(&mut self) -> u64 {
        self.pending_focus_play = true;
        if !matches!(self.focus, FocusPhase::Granted | FocusPhase::Ducked) {
            self.controls.request_focus();
            self.drain_focus_actions(false);
            if self.controls.has_focus() && !self.is_ducked() {
                self.focus = FocusPhase::Granted;
            }
        }
        self.focus_epoch
    }

    pub fn cancel_pending_play_focus(&mut self) {
        if self.pending_focus_play || self.focus == FocusPhase::WaitingForGrant {
            self.controls.cancel_resume();
            self.focus = FocusPhase::Idle;
        }
        self.pending_focus_play = false;
    }

    /// Whether focus was denied or interrupted since `epoch` was captured by `begin_play_focus`.
    pub fn focus_blocked_since(&self, epoch: u64) -> bool {
        self.focus == FocusPhase::Denied
            || (self.focus_epoch != epoch && matches!(self.focus, FocusPhase::TransientLoss { .. }))
    }

    pub(super) fn acquire_focus_for_play(&mut self) -> bool {
        self.pending_focus_play = false;
        self.controls.request_focus();
        self.focus = if self.is_ducked() {
            FocusPhase::Ducked
        } else {
            FocusPhase::Idle
        };
        self.drain_focus_actions(true);
        if self.controls.has_focus()
            && !matches!(
                self.focus,
                FocusPhase::Denied | FocusPhase::TransientLoss { .. }
            )
        {
            if !self.is_ducked() {
                self.focus = FocusPhase::Granted;
            }
            true
        } else {
            if self.focus == FocusPhase::Idle {
                self.focus = FocusPhase::WaitingForGrant;
            }
            self.publish_status();
            false
        }
    }

    fn drain_focus_actions(&mut self, from_play: bool) {
        let actions = self.controls.take_actions();
        if actions.is_empty() {
            return;
        }
        let now = self.clock;
        let mut transient_pause = false;
        for action in actions {
            match action {
                MediaAction::Play | MediaAction::TogglePlayPause if from_play => {
                    transient_pause = false;
                }
                _ => {
                    transient_pause = self.step_media_action(action, now, transient_pause);
                }
            }
        }
    }

    pub(super) fn apply_media_actions(&mut self, now: f64) -> bool {
        let actions = self.controls.take_actions();
        let mut transient_pause = false;
        let mut sought = false;
        for action in actions {
            sought |= matches!(
                action,
                MediaAction::SeekTo(_)
                    | MediaAction::SeekBy(_)
                    | MediaAction::Next
                    | MediaAction::Previous
            );
            transient_pause = self.step_media_action(action, now, transient_pause);
            let playing = self.is_playing();
            let rate = self.rate;
            if let Some(active) = &mut self.active {
                active.listen.commit(now, active.position, rate, playing);
            }
        }
        sought
    }
    #[cfg(test)]
    pub(super) fn action(&mut self, action: MediaAction, now: f64) {
        self.step_media_action(action, now, false);
    }

    fn step_media_action(&mut self, action: MediaAction, now: f64, transient_pause: bool) -> bool {
        self.sync_clock();
        if self.is_remote()
            && matches!(
                action,
                MediaAction::FocusLost
                    | MediaAction::FocusLostTransient
                    | MediaAction::BecomingNoisy
                    | MediaAction::FocusDuck(_)
                    | MediaAction::FocusGained
            )
        {
            return false;
        }
        match action {
            MediaAction::Play => {
                self.play(now);
                false
            }
            MediaAction::TogglePlayPause => {
                self.toggle_play(now);
                false
            }
            MediaAction::Pause => {
                if transient_pause {
                    // Hobel pairs `FocusLostTransient` with `Pause` in the same event batch;
                    // preserve `resume_on_gain` so `FocusGained` still resumes.
                    self.pause_preserving_transient();
                } else {
                    self.pause();
                }
                false
            }
            MediaAction::Stop => {
                self.pause();
                false
            }
            MediaAction::FocusLost => {
                self.handle_focus_lost();
                false
            }
            MediaAction::FocusLostTransient => {
                self.handle_focus_lost_transient();
                true
            }
            MediaAction::BecomingNoisy => {
                self.handle_becoming_noisy();
                false
            }
            MediaAction::SeekTo(position) => {
                self.seek(position);
                false
            }
            MediaAction::SeekBy(delta) => {
                self.seek(self.position() + delta);
                false
            }
            MediaAction::Next => {
                if self.chapter_count() > 0 {
                    self.next_chapter();
                } else if self.track_count() > 1 {
                    self.next_track();
                }
                false
            }
            MediaAction::Previous => {
                if self.chapter_count() > 0 {
                    self.prev_chapter();
                } else if self.track_count() > 1 {
                    self.prev_track();
                }
                false
            }
            MediaAction::FocusDuck(duck) => {
                self.set_ducked(duck);
                false
            }
            MediaAction::FocusGained => {
                self.handle_focus_gained(now);
                false
            }
        }
    }

    fn handle_focus_lost(&mut self) {
        self.pending_focus_play = false;
        self.focus_epoch += 1;
        self.focus = FocusPhase::Denied;
        self.pause_transport_only();
        self.apply_volume();
    }

    fn handle_focus_lost_transient(&mut self) {
        let resume_on_gain = self.is_playing()
            || self.pending_focus_play
            || matches!(
                self.focus,
                FocusPhase::TransientLoss {
                    resume_on_gain: true
                }
            );
        self.pending_focus_play = false;
        self.focus_epoch += 1;
        self.focus = FocusPhase::TransientLoss { resume_on_gain };
        self.pause_transport_only();
        self.apply_volume();
    }

    fn handle_becoming_noisy(&mut self) {
        self.pending_focus_play = false;
        self.focus_epoch += 1;
        self.focus = match self.focus {
            FocusPhase::TransientLoss { .. } => FocusPhase::TransientLoss {
                resume_on_gain: false,
            },
            _ => FocusPhase::Idle,
        };
        self.pause_transport_only();
        self.apply_volume();
    }

    fn handle_focus_gained(&mut self, now: f64) {
        let should_resume = matches!(
            self.focus,
            FocusPhase::WaitingForGrant
                | FocusPhase::TransientLoss {
                    resume_on_gain: true
                }
        );
        self.focus = FocusPhase::Granted;
        self.apply_volume();
        if should_resume {
            self.play(now);
        }
    }

    pub fn refresh_book_metadata(&mut self, updated: &Book) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.book.id != updated.id {
            return;
        }
        let chapters_changed = !updated.chapters.is_empty()
            && (active.book.chapters.len() != updated.chapters.len()
                || active
                    .book
                    .chapters
                    .iter()
                    .zip(&updated.chapters)
                    .any(|(a, b)| {
                        a.id != b.id || a.start != b.start || a.end != b.end || a.title != b.title
                    }));
        let duration_changed = updated.duration > 0.0
            && (active.book.duration <= 0.0
                || (active.book.duration - updated.duration).abs() > 0.5);
        let changed = active.book.title != updated.title
            || active.book.author != updated.author
            || active.book.has_cover != updated.has_cover
            || chapters_changed
            || duration_changed;
        if !changed {
            return;
        }
        active.book.title.clone_from(&updated.title);
        active.book.author.clone_from(&updated.author);
        active.book.has_cover = updated.has_cover;
        if chapters_changed {
            active.book.chapters.clone_from(&updated.chapters);
            active.book.chapter_count = updated.chapters.len();
        }
        if duration_changed {
            active.book.duration = updated.duration;
            active.position = active.position.clamp(0.0, active.book.duration.max(0.0));
        }
        self.publish_metadata();
    }

    pub(super) fn publish_status(&self) {
        if let Some(active) = &self.active {
            let status = if self.is_playing() {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            };
            let rate = if matches!(active.source, Source::Remote { .. }) {
                1.0
            } else {
                f64::from(self.rate)
            };
            self.controls
                .set_playback(status, live_position(active), rate);
        }
    }

    pub fn activate_remote(
        &mut self,
        book: Book,
        tracks: Vec<crate::api::AudioTrack>,
        position: f64,
        now: f64,
        play: bool,
    ) {
        let position = position.clamp(0.0, book.duration.max(0.0));
        let track = track_at_list(&tracks, position);
        self.remote_commands.clear();
        self.activate(book, Source::Remote { tracks, track }, position, now, false);
        if play {
            if let Some(active) = &mut self.active {
                active.transport = Transport::Playing { clock: now };
            }
            self.publish_status();
            self.sync_watchdog();
        }
    }

    /// Returns a remote playback session to local paused standby at `position` so title,
    /// controls, chapters, and position remain intact without an active audio stream.
    pub fn return_to_standby(&mut self, position: f64) {
        self.remote_commands.clear();
        if let Some(active) = &mut self.active {
            active.source = Source::Standby;
            active.transport = Transport::Paused;
            active.position = position.clamp(0.0, active.book.duration.max(0.0));
        }
        self.publish_status();
        self.sync_watchdog();
    }

    /// Reconciles local player state with a status poll from the connected receiver.
    pub fn apply_remote_poll(
        &mut self,
        track_index: usize,
        track_position: f64,
        playing: Option<bool>,
        now: f64,
    ) {
        let before_playing = self.is_playing();
        let before_chapter = self.chapter_index();
        let Some(active) = &mut self.active else {
            return;
        };
        let Source::Remote { tracks, track, .. } = &active.source else {
            return;
        };
        if *track != track_index {
            return;
        }
        let offset = tracks.get(*track).map_or(0.0, |t| t.start_offset);
        let next_pos = (offset + track_position.max(0.0)).clamp(0.0, active.book.duration.max(0.0));
        active.position = next_pos;
        match playing {
            Some(true) => active.transport = Transport::Playing { clock: now },
            Some(false) => active.transport = Transport::Paused,
            None => {}
        }
        if self.chapter_index() != before_chapter {
            self.publish_metadata();
        }
        if before_playing != self.is_playing() {
            self.publish_status();
            self.sync_watchdog();
        }
    }

    /// Advances a multi-track remote session to the next track, or finishes the book when the
    /// final track ends (`None`).
    pub fn remote_track_ended(&mut self, now: f64) -> Option<usize> {
        let Some(active) = &mut self.active else {
            return None;
        };
        let Source::Remote { tracks, track, .. } = &mut active.source else {
            return None;
        };
        if *track + 1 < tracks.len() {
            *track += 1;
            let next_track = *track;
            active.position = tracks[next_track].start_offset;
            active.transport = Transport::Playing { clock: now };
            self.publish_metadata();
            self.publish_status();
            self.sync_watchdog();
            Some(next_track)
        } else {
            active.position = active.book.duration;
            active.transport = Transport::Paused;
            self.publish_status();
            self.sync_watchdog();
            None
        }
    }

    pub(super) fn publish_metadata(&mut self) {
        let index = self.chapter_index();
        let Some(active) = &mut self.active else {
            return;
        };
        active.last_chapter = index;
        let fields = media_fields(&active.book, index);
        let mut metadata = MediaMetadata::new(fields.title)
            .artist(fields.artist)
            .album(fields.album)
            .duration(active.book.duration);
        if let Some(bytes) = &active.artwork {
            #[cfg(target_arch = "wasm32")]
            {
                use base64::Engine;
                let mime = if bytes.starts_with(b"\x89PNG") {
                    "image/png"
                } else if bytes.starts_with(b"RIFF") {
                    "image/webp"
                } else {
                    "image/jpeg"
                };
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                metadata = metadata.artwork_url(format!("data:{mime};base64,{data}"));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                metadata = metadata.artwork_png(bytes.clone());
            }
        }
        self.controls.set_metadata(metadata);
        // Hobel rebuilds the session state from the last published position when the
        // metadata changes, so the fresh one follows at once.
        self.publish_status();
    }
}

pub(super) fn track_at_list(tracks: &[AudioTrack], position: f64) -> usize {
    tracks
        .iter()
        .rposition(|track| position >= track.start_offset)
        .unwrap_or(0)
}

pub(super) fn track_at(session: &PlaySession, position: f64) -> usize {
    track_at_list(&session.audio_tracks, position)
}

pub(super) fn track_position(source: &Source) -> Option<f64> {
    match source {
        Source::Live {
            track,
            player,
            session,
            ..
        } => Some(player.time() + session.audio_tracks[*track].start_offset),
        Source::PublicStream {
            track,
            player,
            tracks,
            ..
        } => Some(player.time() + tracks[*track].start_offset),
        Source::Local {
            track,
            player,
            tracks,
        } => Some(player.time() + tracks[*track].start_offset),
        Source::Demo | Source::Standby | Source::Remote { .. } => None,
    }
}

#[cfg(test)]
#[path = "player_media_tests.rs"]
mod tests;
