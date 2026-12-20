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

impl PlaybackController {
    pub(super) fn action(&mut self, action: MediaAction, now: f64) {
        self.sync_clock();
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
            MediaAction::Next => {
                if self.chapter_count() > 0 {
                    self.next_chapter();
                } else if self.track_count() > 1 {
                    self.next_track();
                }
            }
            MediaAction::Previous => {
                if self.chapter_count() > 0 {
                    self.prev_chapter();
                } else if self.track_count() > 1 {
                    self.prev_track();
                }
            }
            MediaAction::FocusDuck(duck) => self.set_ducked(duck),
            MediaAction::FocusGained => self.set_ducked(false),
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
                .set_playback(status, live_position(active), f64::from(self.rate));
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
        Source::Demo => None,
    }
}

#[cfg(test)]
#[path = "player_media_tests.rs"]
mod tests;
