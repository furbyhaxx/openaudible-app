//! Local files that cannot be played, and when they may be tried again.
//!
//! A file stays hidden while its size and modification time still match the
//! moment it was judged unplayable. A change in either is the signal that the
//! bytes might play now, so the file is shown again and probed or played from scratch.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::local::{LocalChapter, LocalTrack, ScannedBook};

/// Size and modification time captured when a file was judged unplayable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub size: Option<u64>,
    pub modified_ms: Option<u64>,
}

/// Identity of a local file a playback failure just rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    pub key: String,
    pub size: Option<u64>,
    pub modified_ms: Option<u64>,
}

impl FileIdentity {
    pub fn from_track(track: &LocalTrack) -> Self {
        Self {
            key: file_key(&track.path, track.uri.as_deref()),
            size: track.file_size,
            modified_ms: track.modified_ms,
        }
    }

    pub fn stamp(&self) -> FileStamp {
        FileStamp {
            size: self.size,
            modified_ms: self.modified_ms,
        }
    }
}

pub fn file_key(path: &str, uri: Option<&str>) -> String {
    match uri.map(str::trim).filter(|uri| !uri.is_empty()) {
        Some(uri) => format!("uri:{uri}"),
        None => format!("path:{path}"),
    }
}

/// Whether `reason` is a decode or container failure, not a missing file or a device error.
pub fn is_unplayable_reason(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    const TRANSIENT: &[&str] = &[
        "seek",
        "audio output",
        "output device",
        "permission",
        "access denied",
        "not found",
        "no such file",
        "network",
        "timed out",
        "timeout",
        "temporarily",
        "connection",
        "offline",
        "not available",
    ];
    if TRANSIENT.iter().any(|marker| reason.contains(marker)) {
        return false;
    }
    const DECODE: &[&str] = &[
        "no playable",
        "unsupported",
        "codec",
        "format",
        "decode",
        "demux",
        "invalid",
        "corrupt",
        "malformed",
        "not audio",
        "opus",
    ];
    DECODE.iter().any(|marker| reason.contains(marker))
}

/// Whether `reason` is an audio output device failure rather than a missing or damaged file.
pub fn is_device_error(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    [
        "audio output",
        "output device",
        "audio device",
        "pulseaudio",
        "alsa",
    ]
    .iter()
    .any(|marker| reason.contains(marker))
}

/// True when the file's size or mtime no longer matches the hidden stamp.
pub fn changed(saved: &FileStamp, size: Option<u64>, modified_ms: Option<u64>) -> bool {
    stamp_field_changed(saved.size, size) || stamp_field_changed(saved.modified_ms, modified_ms)
}

fn stamp_field_changed(saved: Option<u64>, now: Option<u64>) -> bool {
    match (saved, now) {
        (Some(saved), Some(now)) => saved != now,
        (None, Some(_)) => true,
        _ => false,
    }
}

pub fn track_hidden(track: &LocalTrack, records: &HashMap<String, FileStamp>) -> bool {
    let key = file_key(&track.path, track.uri.as_deref());
    if let Some(saved) = records.get(&key) {
        return !changed(saved, track.file_size, track.modified_ms);
    }
    track.playable == Some(false)
}

/// Drops stamps whose file changed, and records files the probe found unplayable.
pub fn reconcile(records: &mut HashMap<String, FileStamp>, book: &ScannedBook) -> bool {
    let mut updated = false;
    for track in &book.tracks {
        let key = file_key(&track.path, track.uri.as_deref());
        if records
            .get(&key)
            .is_some_and(|saved| changed(saved, track.file_size, track.modified_ms))
        {
            records.remove(&key);
            updated = true;
        }
        if track.playable == Some(false) {
            let stamp = FileStamp {
                size: track.file_size,
                modified_ms: track.modified_ms,
            };
            if records.get(&key) != Some(&stamp) {
                records.insert(key, stamp);
                updated = true;
            }
        }
    }
    updated
}

/// The book as it should be shown and played, or `None` when every file is hidden.
pub fn project(book: &ScannedBook, records: &HashMap<String, FileStamp>) -> Option<ScannedBook> {
    if book.tracks.is_empty() {
        return book.ebook.is_some().then(|| book.clone());
    }
    let kept: Vec<LocalTrack> = book
        .tracks
        .iter()
        .filter(|track| !track_hidden(track, records))
        .cloned()
        .collect();
    if kept.is_empty() {
        return None;
    }
    if kept.len() == book.tracks.len() {
        return Some(book.clone());
    }
    let mut out = book.clone();
    let (tracks, chapters, duration) = retimeline(&kept);
    out.tracks = tracks;
    out.chapters = chapters;
    out.duration = duration;
    Some(out)
}

/// Snapshot of one track's identity and timeline span when positions were last mapped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackSpan {
    pub key: String,
    #[serde(default)]
    pub title: String,
    pub start_offset: f64,
    pub duration: f64,
}

impl TrackSpan {
    pub fn from_track(track: &LocalTrack) -> Self {
        Self {
            key: file_key(&track.path, track.uri.as_deref()),
            title: track.title.clone(),
            start_offset: track.start_offset,
            duration: track.duration.max(0.0),
        }
    }
}

/// Result of translating a saved position or clip from an earlier timeline onto a current one.
#[derive(Clone, Debug, PartialEq)]
pub enum RemapOutcome {
    Mapped {
        position: f64,
    },
    MissingTrack {
        position: f64,
        track_label: String,
        previous_time: f64,
    },
}

impl RemapOutcome {
    pub fn position(&self) -> f64 {
        match *self {
            Self::Mapped { position } | Self::MissingTrack { position, .. } => position,
        }
    }
}

pub fn timeline_spans(tracks: &[LocalTrack]) -> Vec<TrackSpan> {
    tracks.iter().map(TrackSpan::from_track).collect()
}

/// True when the timeline carries probed durations so track offsets can be mapped reliably.
pub fn timeline_usable(tracks: &[TrackSpan]) -> bool {
    !tracks.is_empty() && tracks.iter().any(|track| track.duration > 0.0)
}

/// True when two timelines have the same track keys in order with matching offsets and lengths.
pub fn timelines_match(a: &[TrackSpan], b: &[TrackSpan]) -> bool {
    const EPS: f64 = 1e-3;
    a.len() == b.len()
        && a.iter().zip(b).all(|(lhs, rhs)| {
            lhs.key == rhs.key
                && (lhs.start_offset - rhs.start_offset).abs() <= EPS
                && (lhs.duration - rhs.duration).abs() <= EPS
        })
}

pub fn track_display_label(title: &str, key: &str) -> String {
    let trimmed = title.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    let raw = key
        .strip_prefix("path:")
        .or_else(|| key.strip_prefix("uri:"))
        .unwrap_or(key);
    std::path::Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(raw)
        .to_owned()
}

/// Rebuilds offsets so a dropped file does not leave a hole in the timeline.
pub fn retimeline(tracks: &[LocalTrack]) -> (Vec<LocalTrack>, Vec<LocalChapter>, f64) {
    let mut offset = 0.0;
    let mut out = Vec::with_capacity(tracks.len());
    let mut chapters = Vec::with_capacity(tracks.len());
    for (index, track) in tracks.iter().enumerate() {
        let duration = track.duration.max(0.0);
        chapters.push(LocalChapter {
            id: index as u32,
            start: offset,
            end: offset + duration,
            title: track.title.clone(),
        });
        let mut track = track.clone();
        track.start_offset = offset;
        offset += duration;
        out.push(track);
    }
    (out, chapters, offset)
}

/// Translates a point from `from` onto `to` through surviving track identities and offsets.
pub fn map_timeline_point(from: &[TrackSpan], to: &[TrackSpan], position: f64) -> RemapOutcome {
    if to.is_empty() {
        return RemapOutcome::Mapped { position: 0.0 };
    }
    let end = to
        .last()
        .map(|track| track.start_offset + track.duration.max(0.0))
        .unwrap_or(0.0);
    let pos = if position.is_finite() {
        position.max(0.0)
    } else {
        0.0
    };
    if from.is_empty() {
        return RemapOutcome::Mapped {
            position: pos.clamp(0.0, end),
        };
    }
    let index = from
        .iter()
        .rposition(|track| pos >= track.start_offset)
        .unwrap_or(0);
    let source = &from[index];
    let into = (pos - source.start_offset).max(0.0);
    if let Some(kept) = to.iter().find(|track| track.key == source.key) {
        let within = into.min(kept.duration.max(0.0));
        return RemapOutcome::Mapped {
            position: (kept.start_offset + within).min(end),
        };
    }
    let recovery = from[index + 1..]
        .iter()
        .find_map(|after| to.iter().find(|kept| kept.key == after.key))
        .map(|track| track.start_offset)
        .unwrap_or(end)
        .clamp(0.0, end);
    RemapOutcome::MissingTrack {
        position: recovery,
        track_label: track_display_label(&source.title, &source.key),
        previous_time: pos,
    }
}

/// Maps a position on the full file list onto the visible timeline.
pub fn map_position(original: &[LocalTrack], projected: &[LocalTrack], position: f64) -> f64 {
    map_timeline_point(
        &timeline_spans(original),
        &timeline_spans(projected),
        position,
    )
    .position()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, offset: f64, duration: f64, size: u64, modified: u64) -> LocalTrack {
        LocalTrack::from_persisted(
            path.into(),
            None,
            path.into(),
            offset,
            duration,
            Some(size),
            Some(modified),
            Some(true),
        )
    }

    fn book(tracks: Vec<LocalTrack>) -> ScannedBook {
        let duration = tracks.iter().map(|track| track.duration).sum();
        ScannedBook::from_persisted(
            "book".into(),
            "src".into(),
            "Title".into(),
            String::new(),
            "Author".into(),
            String::new(),
            String::new(),
            String::new(),
            Vec::new(),
            String::new(),
            String::new(),
            duration,
            Vec::new(),
            tracks,
            None,
            None,
            false,
            0,
            true,
            0,
            None,
        )
    }

    #[test]
    fn unchanged_unplayable_file_stays_hidden_and_a_change_shows_it() {
        let mut records = HashMap::new();
        let file = track("a.mp3", 0.0, 10.0, 100, 5);
        records.insert(
            file_key(&file.path, None),
            FileIdentity::from_track(&file).stamp(),
        );
        assert!(track_hidden(&file, &records));

        let grown = track("a.mp3", 0.0, 10.0, 140, 5);
        assert!(changed(
            records.get(&file_key("a.mp3", None)).unwrap(),
            grown.file_size,
            grown.modified_ms
        ));
        assert!(!track_hidden(&grown, &records));

        let touched = track("a.mp3", 0.0, 10.0, 100, 9);
        assert!(!track_hidden(&touched, &records));
    }

    #[test]
    fn probe_failure_hides_until_the_file_changes_and_is_playable() {
        let mut bad = track("bad.m4b", 0.0, 0.0, 20, 3);
        bad.playable = Some(false);
        let mut records = HashMap::new();
        let scanned = book(vec![bad.clone(), track("ok.mp3", 0.0, 8.0, 8, 1)]);
        assert!(reconcile(&mut records, &scanned));
        assert!(track_hidden(&bad, &records));

        let mut replaced = bad.clone();
        replaced.file_size = Some(21);
        replaced.playable = Some(true);
        let rescanned = book(vec![replaced, track("ok.mp3", 0.0, 8.0, 8, 1)]);
        assert!(reconcile(&mut records, &rescanned));
        let shown = project(&rescanned, &records).unwrap();
        assert_eq!(shown.tracks.len(), 2);
    }

    #[test]
    fn dropped_file_is_skipped_and_later_position_maps_onto_the_next_file() {
        let first = track("a.mp3", 0.0, 10.0, 1, 1);
        let second = track("b.mp3", 10.0, 5.0, 2, 1);
        let third = track("c.mp3", 15.0, 7.0, 3, 1);
        let mut records = HashMap::new();
        records.insert(
            file_key(&second.path, None),
            FileIdentity::from_track(&second).stamp(),
        );
        let shown = project(&book(vec![first.clone(), second, third.clone()]), &records).unwrap();
        assert_eq!(
            shown
                .tracks
                .iter()
                .map(|track| track.path.as_str())
                .collect::<Vec<_>>(),
            ["a.mp3", "c.mp3"]
        );
        assert_eq!(shown.tracks[1].start_offset, 10.0);
        assert_eq!(shown.duration, 17.0);
        assert_eq!(map_position(&shown.tracks, &shown.tracks, 4.0), 4.0);
        let original = [first, track("b.mp3", 10.0, 5.0, 2, 1), third];
        assert_eq!(map_position(&original, &shown.tracks, 12.0), 10.0);
    }

    #[test]
    fn device_and_missing_file_errors_are_not_treated_as_unplayable() {
        assert!(is_unplayable_reason(
            "Could not play this audio track (no playable audio track)."
        ));
        assert!(is_unplayable_reason("audio decode error: invalid data"));
        assert!(!is_unplayable_reason("audio seek failed: reset"));
        assert!(!is_unplayable_reason("No such file or directory"));
        assert!(!is_unplayable_reason("couldn't open audio output"));
    }

    #[test]
    fn timeline_point_maps_before_inside_and_after_removed_tracks_without_double_shift() {
        let full = timeline_spans(&[
            track("a.mp3", 0.0, 10.0, 1, 1),
            track("b.mp3", 10.0, 5.0, 2, 1),
            track("c.mp3", 15.0, 7.0, 3, 1),
        ]);
        let shortened = timeline_spans(&[
            track("a.mp3", 0.0, 10.0, 1, 1),
            track("c.mp3", 10.0, 7.0, 3, 1),
        ]);
        assert_eq!(
            map_timeline_point(&full, &shortened, 4.0),
            RemapOutcome::Mapped { position: 4.0 }
        );
        assert_eq!(
            map_timeline_point(&full, &shortened, 12.0),
            RemapOutcome::MissingTrack {
                position: 10.0,
                track_label: "b.mp3".into(),
                previous_time: 12.0,
            }
        );
        assert_eq!(
            map_timeline_point(&full, &shortened, 18.0),
            RemapOutcome::Mapped { position: 13.0 }
        );

        assert!(timelines_match(&shortened, &shortened));
        assert!(!timelines_match(&full, &shortened));
        assert_eq!(
            map_timeline_point(&shortened, &full, 13.0),
            RemapOutcome::Mapped { position: 18.0 }
        );
    }

    #[test]
    fn timeline_point_maps_removed_last_track_to_surviving_end() {
        let full = timeline_spans(&[
            track("a.mp3", 0.0, 10.0, 1, 1),
            track("b.mp3", 10.0, 5.0, 2, 1),
        ]);
        let shortened = timeline_spans(&[track("a.mp3", 0.0, 10.0, 1, 1)]);
        assert_eq!(
            map_timeline_point(&full, &shortened, 12.5),
            RemapOutcome::MissingTrack {
                position: 10.0,
                track_label: "b.mp3".into(),
                previous_time: 12.5,
            }
        );
        assert!(!timeline_usable(&timeline_spans(&[track(
            "quick.mp3",
            0.0,
            0.0,
            1,
            1
        )])));
    }
}
