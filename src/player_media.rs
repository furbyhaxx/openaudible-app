use hobel::{MediaAction, MediaMetadata, MediaPlaybackStatus, Player, PlayerState};

use super::{PlaybackController, Source};
use crate::api::PlaySession;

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

impl PlaybackController {
    pub(super) fn action(&mut self, action: MediaAction, now: f64) {
        match action {
            MediaAction::Play => self.play(now),
            MediaAction::TogglePlayPause => self.toggle_play(now),
            MediaAction::Pause
            | MediaAction::Stop
            | MediaAction::FocusLost
            | MediaAction::FocusLostTransient
            | MediaAction::BecomingNoisy => self.pause(),
            MediaAction::SeekTo(position) => self.seek(position),
            MediaAction::SeekBy(delta) => self.seek(self.position() + delta),
            MediaAction::Next => self.jump_to_chapter(self.chapter_index().map_or(0, |i| i + 1)),
            MediaAction::Previous => {
                self.jump_to_chapter(self.chapter_index().unwrap_or(0).saturating_sub(1))
            }
            MediaAction::FocusDuck(duck) => self.set_volume(if duck { 0.2 } else { 1.0 }),
            MediaAction::FocusGained => self.set_volume(1.0),
        }
    }

    fn set_volume(&self, volume: f32) {
        if let Some(player) = self.active.as_ref().and_then(|a| a.source.player()) {
            player.set_volume(volume);
        }
    }

    pub(super) fn publish_status(&self) {
        if let Some(active) = &self.active {
            let status = if self.is_playing() {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            };
            self.controls
                .set_playback(status, active.position, f64::from(self.rate));
        }
    }

    pub(super) fn publish_metadata(&mut self) {
        let index = self.chapter_index();
        let Some(active) = &mut self.active else {
            return;
        };
        active.last_chapter = index;
        let title = index.map_or(&active.book.title, |i| &active.book.chapters[i].title);
        let mut metadata = MediaMetadata::new(title)
            .artist(&active.book.author)
            .album(&active.book.title)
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
    }
}

pub(super) fn track_at(session: &PlaySession, position: f64) -> usize {
    session
        .audio_tracks
        .iter()
        .rposition(|track| position >= track.start_offset)
        .unwrap_or(0)
}

pub(super) fn track_position(source: &Source) -> Option<f64> {
    match source {
        Source::Live {
            track,
            player,
            session,
            ..
        } => Some(player.time() + session.audio_tracks[*track].start_offset),
        Source::Local {
            track,
            player,
            tracks,
        } => Some(player.time() + tracks[*track].start_offset),
        Source::Demo => None,
    }
}
