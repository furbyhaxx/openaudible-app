use std::collections::HashSet;
use std::path::Path;

use super::layout::{self, normalized, sequence};
use super::probe::{self, TrackProbe};
use super::sidecar::Metadata;
use super::{LocalChapter, ScannedBook};

/// Applies probed tags to a quick-indexed book: empty fields are filled and fields that came from
/// the folder layout are replaced, while anything else (sidecar values) is kept.
pub(super) fn merge_tags(out: &mut ScannedBook, tags: Metadata) {
    let hints = path_hints(out);
    let inferred = |value: &str| hints.contains(&normalized(value));
    if !tags.title.is_empty() && (out.title.is_empty() || inferred(&out.title)) {
        out.title = tags.title.clone();
    }
    if out.subtitle.is_empty() {
        out.subtitle.clone_from(&tags.subtitle);
    }
    if !tags.author.is_empty() && (out.author.is_empty() || inferred(&out.author)) {
        out.author.clone_from(&tags.author);
    }
    if out.narrator.is_empty() {
        out.narrator.clone_from(&tags.narrator);
    }
    if out.description.is_empty() {
        out.description.clone_from(&tags.description);
    }
    if out.language.is_empty() {
        out.language.clone_from(&tags.language);
    }
    if out.genres.is_empty() {
        out.genres.clone_from(&tags.genres);
    }
    if out.year.is_empty() {
        out.year.clone_from(&tags.year);
    }
    let (name, position) = out
        .series
        .rsplit_once(" #")
        .map_or((out.series.as_str(), ""), |(name, position)| {
            (name, position)
        });
    if !tags.series.is_empty() && (name.is_empty() || inferred(name)) {
        let position = if tags.series_position.is_empty() {
            position.to_owned()
        } else {
            tags.series_position.clone()
        };
        out.series = Metadata {
            series: tags.series,
            series_position: position,
            ..Metadata::default()
        }
        .series_label();
    }
}

/// Normalized folder and file names of a book's first track, the only places the quick pass
/// infers a title, author or series from.
fn path_hints(book: &ScannedBook) -> HashSet<String> {
    let mut hints = HashSet::new();
    let Some(track) = book.tracks.first() else {
        return hints;
    };
    let parts: Vec<&str> = Path::new(&track.path)
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let name = if index + 1 == parts.len() {
            Path::new(part)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(part)
        } else {
            part
        };
        hints.insert(normalized(name));
        hints.insert(normalized(layout::track_title(name)));
        if let Some(seq) = sequence(name) {
            hints.insert(normalized(seq.title));
        }
    }
    hints.remove("");
    hints
}

pub(super) struct Placed {
    pub(super) title: String,
    pub(super) start: f64,
    pub(super) duration: f64,
    pub(super) playable: Option<bool>,
}

pub(super) struct Timeline {
    pub(super) tracks: Vec<Placed>,
    /// Unfinished chapter candidates from the audio files (embedded chapters offset to the book
    /// timeline, or one synthetic chapter per file without any).
    pub(super) chapters: Vec<LocalChapter>,
    pub(super) duration: f64,
    pub(super) has_cover: bool,
    /// False while any file could not be read reliably, so the book is probed again later.
    pub(super) complete: bool,
}

/// Lays probed tracks (already in playback order) on the book timeline and folds their tags into
/// `meta`. Shared by the full scan and on-demand enrichment so both give the same result.
/// `floor` is the duration to fall back to when no file reports one.
pub(super) fn timeline(
    entries: Vec<(String, TrackProbe)>,
    single: bool,
    owned: bool,
    floor: f64,
    meta: &mut Metadata,
) -> Timeline {
    let has_cover = entries.iter().any(|(_, probe)| probe.has_cover);
    let complete = entries.iter().all(|(_, probe)| probe.playable.is_some());
    let measured: f64 = entries
        .iter()
        .map(|(_, probe)| probe.metadata.duration)
        .sum();
    let mut duration = if measured > 0.0 {
        measured
    } else {
        entries
            .iter()
            .flat_map(|(_, probe)| &probe.metadata.chapters)
            .map(|chapter| chapter.end)
            .fold(floor, f64::max)
    };
    let mut offset = 0.0;
    let mut chapters = Vec::new();
    let mut tracks = Vec::with_capacity(entries.len());
    for (fallback, mut probe) in entries {
        let own = std::mem::take(&mut probe.metadata.chapters);
        let track_duration = if single {
            duration
        } else if probe.metadata.duration > 0.0 {
            probe.metadata.duration
        } else {
            own.iter().map(|chapter| chapter.end).fold(0.0, f64::max)
        };
        let title = if probe.metadata.title.is_empty() {
            fallback
        } else {
            probe.metadata.title.clone()
        };
        if single {
            chapters = own;
            if probe.metadata.title.is_empty() || (owned && !probe.album.is_empty()) {
                probe.metadata.title = probe.album;
            }
        } else {
            let own = probe::finish_chapters(own, track_duration);
            if !own.is_empty() {
                chapters.extend(own.into_iter().map(|chapter| LocalChapter {
                    start: chapter.start + offset,
                    end: chapter.end + offset,
                    ..chapter
                }));
            } else if track_duration > 0.0 {
                chapters.push(LocalChapter {
                    id: 0,
                    start: offset,
                    end: offset + track_duration,
                    title: title.clone(),
                });
            }
            probe.metadata.title = probe.album;
        }
        tracks.push(Placed {
            title,
            start: offset,
            duration: track_duration,
            playable: probe.playable,
        });
        probe.metadata.duration = 0.0;
        meta.fill(probe.metadata);
        offset += track_duration;
    }
    if !single {
        duration = duration.max(offset);
    }
    Timeline {
        tracks,
        chapters,
        duration,
        has_cover,
        complete,
    }
}
