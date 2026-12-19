use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

use hobel::{FileHandle, FolderEntry, FolderHandle};

use super::layout::{self, disc_number, file_order, normalized, sequence};
use super::probe::{self, TrackProbe};
use super::sidecar::{self, Metadata};
use super::{GroupingMode, LocalChapter, LocalTrack, ScanProgress, ScannedBook};

const AUDIO: &[&str] = &[
    "m4b", "m4a", "mp3", "mp4", "opus", "ogg", "flac", "wav", "aac", "aiff", "alac", "wma",
];

struct Directory {
    name: String,
    files: Vec<FileHandle>,
    children: Vec<Directory>,
    has_audio: bool,
    series: Option<String>,
    author: Option<String>,
}

struct WalkCounter<'a> {
    folders: usize,
    files: usize,
    last_emit: Instant,
    on_progress: &'a mut dyn FnMut(ScanProgress),
}

impl WalkCounter<'_> {
    fn tick(&mut self, added_files: usize) {
        self.folders += 1;
        self.files += added_files;
        if self.folders == 1
            || self.folders.is_multiple_of(8)
            || self.last_emit.elapsed().as_millis() >= 90
        {
            self.last_emit = Instant::now();
            (self.on_progress)(ScanProgress::Listing {
                folders: self.folders,
                files: self.files,
            });
        }
    }
}

impl Directory {
    fn read(
        folder: &FolderHandle,
        parents: &mut HashSet<String>,
        counter: &mut Option<WalkCounter<'_>>,
    ) -> Result<Self, String> {
        let uri = folder.uri();
        if let Some(uri) = uri
            && !parents.insert(uri.into())
        {
            return Err(format!(
                "A document folder contains itself: {}",
                folder.name()
            ));
        }
        let mut directories = Vec::new();
        let mut files = Vec::new();
        let mut children =
            entries(folder).map_err(|error| format!("Cannot list {}: {error}", folder.name()))?;
        children.sort_by(|a, b| a.name().cmp(b.name()));
        let mut audio_count = 0usize;
        for child in children
            .into_iter()
            .filter(|entry| !entry.name().starts_with('.'))
        {
            match child {
                FolderEntry::File(file) => {
                    if is_audio(&file) {
                        audio_count += 1;
                    }
                    files.push(file);
                }
                FolderEntry::Folder(folder) => {
                    directories.push(Directory::read(&folder, parents, counter)?)
                }
            }
        }
        if let Some(c) = counter.as_mut() {
            c.tick(audio_count);
        }
        if let Some(uri) = uri {
            parents.remove(uri);
        }
        Ok(Self {
            name: folder.name().into(),
            series: sidecar::named_nfo(&files, "series.nfo", &["title", "name"]),
            author: sidecar::named_nfo(&files, "author.nfo", &["name", "title"]),
            has_audio: audio_count > 0 || directories.iter().any(|dir| dir.has_audio),
            files,
            children: directories,
        })
    }

    fn audio(&self) -> impl Iterator<Item = &FileHandle> {
        self.files.iter().filter(|file| is_audio(file))
    }

    fn has_book_sidecar(&self) -> bool {
        self.files
            .iter()
            .any(|file| sidecar::book_marker(file.name()))
    }

    fn sibling_sidecar(&self, file: &FileHandle) -> Option<&Directory> {
        self.children.iter().find(|child| {
            child.name == stem(file)
                && (child.has_book_sidecar() || sidecar::cover(&[&child.files], None).is_some())
                && !child.has_audio
        })
    }
}

fn is_audio(file: &FileHandle) -> bool {
    file.extension()
        .is_some_and(|ext| AUDIO.iter().any(|audio| ext.eq_ignore_ascii_case(audio)))
}

fn entries(folder: &FolderHandle) -> io::Result<Vec<FolderEntry>> {
    let Some(path) = folder.path() else {
        return folder.list_entries();
    };
    std::fs::read_dir(path)?
        .filter_map(|entry| {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return Some(Err(error)),
            };
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                return None;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => Some(Ok(FolderEntry::Folder(
                    FolderHandle::from_path(entry.path()),
                ))),
                Ok(kind) if kind.is_file() => {
                    Some(Ok(FolderEntry::File(FileHandle::from_path(entry.path()))))
                }
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            }
        })
        .collect()
}

pub(super) fn folder(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
) -> Result<Vec<ScannedBook>, String> {
    let root = Directory::read(folder, &mut HashSet::new(), &mut None)?;
    let mut scanner = Scanner {
        source_id,
        grouping,
        entries: Vec::new(),
    };
    scanner.visit(&root, &mut Vec::new());
    Ok(scanner
        .entries
        .into_iter()
        .map(|entry| build_book(source_id, entry, true))
        .collect())
}

pub(super) fn folder_progressive(
    source_id: &str,
    folder: &FolderHandle,
    grouping: GroupingMode,
    existing: &HashMap<String, ScannedBook>,
    on_progress: &mut dyn FnMut(ScanProgress),
) -> Result<Vec<ScannedBook>, String> {
    let mut counter = Some(WalkCounter {
        folders: 0,
        files: 0,
        last_emit: Instant::now(),
        on_progress,
    });
    let root = Directory::read(folder, &mut HashSet::new(), &mut counter)?;
    drop(counter);

    let mut scanner = Scanner {
        source_id,
        grouping,
        entries: Vec::new(),
    };
    scanner.visit(&root, &mut Vec::new());

    // Pass 1: fast index using directory layout, filenames, and sidecar JSON/NFO without opening
    // audio files. Reuse persisted books whose track/cover fingerprint has not changed.
    let total = scanner.entries.len();
    let mut quick_books = Vec::with_capacity(total);
    let mut to_enrich: Vec<(usize, BookEntry<'_>)> = Vec::new();
    for (idx, entry) in scanner.entries.into_iter().enumerate() {
        let quick = build_book_ref(source_id, &entry, false);
        if let Some(cached) = existing.get(&quick.id)
            && cached.metadata_complete
            && cached.fingerprint != 0
            && cached.fingerprint == quick.fingerprint
        {
            // Keep persisted metadata (title, author, narrator, duration, chapters,
            // has_embedded_cover) while refreshing live file handles from this directory walk.
            let mut merged = cached.clone();
            merged.cover = quick.cover;
            merged.cover_path = quick.cover_path;
            merged.cover_uri = quick.cover_uri;
            if merged.tracks.len() == quick.tracks.len() {
                let live_by_path: HashMap<&str, &LocalTrack> = quick
                    .tracks
                    .iter()
                    .map(|t| (t.path.as_str(), t))
                    .collect();
                for track in &mut merged.tracks {
                    if let Some(live) = live_by_path.get(track.path.as_str()) {
                        track.handle = live.handle.clone();
                        track.uri = live.uri.clone();
                        track.file_size = live.file_size;
                        track.modified_ms = live.modified_ms;
                    }
                }
            }
            quick_books.push(merged);
        } else {
            quick_books.push(quick);
            to_enrich.push((idx, entry));
        }
    }

    let total = quick_books.len();
    on_progress(ScanProgress::Indexed {
        books: quick_books.clone(),
    });

    if to_enrich.is_empty() {
        return Ok(quick_books);
    }

    // Pass 2: deep audio probe ONLY for new or changed books, flushed in coarse batches so the
    // UI thread stays responsive and never thrashes.
    let mut final_books = quick_books;
    let already_done = total.saturating_sub(to_enrich.len());
    let mut batch = Vec::new();
    let mut last_flush = Instant::now();
    for (probed_idx, (slot, entry)) in to_enrich.into_iter().enumerate() {
        let book = build_book(source_id, entry, true);
        final_books[slot] = book.clone();
        batch.push(book);
        let completed = already_done + probed_idx + 1;
        let should_flush = completed == total
            || batch.len() >= 16
            || last_flush.elapsed().as_millis() >= 650;
        if should_flush {
            last_flush = Instant::now();
            on_progress(ScanProgress::Enriched {
                completed,
                total,
                batch: std::mem::take(&mut batch),
            });
        }
    }
    Ok(final_books)
}

/// Enriches a quick-indexed book on demand when opened or played before background probing lands.
pub(super) fn enrich_single_book(book: &ScannedBook) -> ScannedBook {
    if book.metadata_complete || book.tracks.is_empty() {
        return book.clone();
    }
    let single = book.tracks.len() == 1;
    let mut probes: Vec<(LocalTrack, TrackProbe)> = book
        .tracks
        .iter()
        .map(|track| (track.clone(), probe::track(&track.handle)))
        .collect();
    probes.sort_by_key(|(track, probe)| {
        let stem_str = Path::new(&track.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&track.path);
        let (disc, part) = file_order(stem_str);
        (
            probe.disc.or(disc).unwrap_or(1),
            probe.track.or(part).unwrap_or(u32::MAX),
            track.path.clone(),
        )
    });
    let has_embedded_cover = book.has_embedded_cover || probes.iter().any(|(_, p)| p.has_cover);
    let measured_duration: f64 = probes.iter().map(|(_, p)| p.metadata.duration).sum();
    let duration = if measured_duration > 0.0 {
        measured_duration
    } else {
        book.duration.max(
            probes
                .iter()
                .flat_map(|(_, p)| &p.metadata.chapters)
                .map(|c| c.end)
                .fold(0.0, f64::max),
        )
    };
    let mut offset = 0.0;
    let mut track_chapters = Vec::new();
    let mut tracks = Vec::with_capacity(probes.len());
    let mut probe_meta = Metadata::default();
    for (mut track, mut probe) in probes {
        let track_duration = if single {
            duration
        } else {
            probe.metadata.duration
        };
        let title = if probe.metadata.title.is_empty() {
            track.title.clone()
        } else {
            probe.metadata.title.clone()
        };
        track.title = title.clone();
        track.start_offset = offset;
        track.duration = track_duration;
        track.playable = probe.playable;
        tracks.push(track);
        if single {
            track_chapters = std::mem::take(&mut probe.metadata.chapters);
            if probe.metadata.title.is_empty() && !probe.album.is_empty() {
                probe.metadata.title = probe.album;
            }
        } else {
            track_chapters.push(LocalChapter {
                id: track_chapters.len() as u32,
                start: offset,
                end: offset + track_duration,
                title,
            });
            probe.metadata.title = probe.album;
            probe.metadata.chapters.clear();
        }
        probe.metadata.duration = 0.0;
        probe_meta.fill(probe.metadata);
        offset += track_duration;
    }

    let mut out = book.clone();
    let series_label = probe_meta.series_label();
    if out.author.is_empty() {
        out.author = probe_meta.author;
    }
    if out.narrator.is_empty() {
        out.narrator = probe_meta.narrator;
    }
    if out.description.is_empty() {
        out.description = probe_meta.description;
    }
    if out.series.is_empty() {
        out.series = series_label;
    }
    if out.genres.is_empty() {
        out.genres = probe_meta.genres;
    }
    if out.year.is_empty() {
        out.year = probe_meta.year;
    }
    if duration > 0.0 {
        out.duration = duration;
    }
    if out.chapters.is_empty() {
        out.chapters = if single {
            probe::finish_chapters(track_chapters, out.duration)
        } else {
            track_chapters
        };
    }
    out.tracks = tracks;
    out.has_embedded_cover = has_embedded_cover;
    out.metadata_complete = true;
    out
}

struct Scanner<'a> {
    source_id: &'a str,
    grouping: GroupingMode,
    entries: Vec<BookEntry<'a>>,
}

#[derive(Clone, Copy)]
struct Track<'a> {
    file: &'a FileHandle,
    subdirectory: Option<&'a str>,
}

struct Book<'a> {
    tracks: Vec<Track<'a>>,
    owned: bool,
    episodes: bool,
    sibling: Option<&'a Directory>,
}

struct BookEntry<'a> {
    trail: Vec<&'a Directory>,
    book: Book<'a>,
}

impl<'a> Scanner<'a> {
    fn visit(&mut self, dir: &'a Directory, trail: &mut Vec<&'a Directory>) {
        trail.push(dir);
        let files: Vec<_> = dir.audio().collect();
        let children = if self.grouping == GroupingMode::Auto && files.is_empty() {
            collapsed_children(dir)
        } else {
            None
        };
        if let Some(tracks) = children {
            self.push(
                trail,
                Book {
                    tracks,
                    owned: true,
                    episodes: false,
                    sibling: None,
                },
            );
        } else {
            if !files.is_empty() {
                self.group(trail, files);
            }
            for child in &dir.children {
                self.visit(child, trail);
            }
        }
        trail.pop();
    }

    fn group(&mut self, trail: &[&'a Directory], files: Vec<&'a FileHandle>) {
        let dir = *trail.last().unwrap();
        let root = trail.len() == 1;
        let siblings: Vec<_> = files.iter().map(|file| dir.sibling_sidecar(file)).collect();
        let stems = files.iter().map(|file| stem(file)).collect::<Vec<_>>();
        let grouped = match self.grouping {
            GroupingMode::Auto => {
                dir.has_book_sidecar()
                    || (files.len() > 1
                        && siblings.iter().all(Option::is_none)
                        && layout::multipart(&stems))
            }
            GroupingMode::PerFile => false,
            GroupingMode::PerDirectory => !root,
        };
        let sibling = (files.len() == 1).then(|| siblings[0]).flatten();
        let tracks = files.into_iter().map(|file| Track {
            file,
            subdirectory: None,
        });
        if grouped {
            self.push(
                trail,
                Book {
                    tracks: tracks.collect(),
                    owned: true,
                    episodes: false,
                    sibling,
                },
            );
            return;
        }
        for (track, sibling) in tracks.zip(siblings) {
            let single_owned = !root
                && stems.len() == 1
                && sibling.is_none()
                && dir.series.is_none()
                && (normalized(layout::track_title(&dir.name))
                    == normalized(layout::track_title(stem(track.file)))
                    || (trail.len() >= 3
                        && (sequence(stem(track.file)).is_none()
                            || layout::part_token(stem(track.file)).is_some()))
                    || trail.len() >= 4);
            self.push(
                trail,
                Book {
                    tracks: vec![track],
                    owned: self.grouping != GroupingMode::PerFile && single_owned,
                    episodes: !root && stems.len() > 1,
                    sibling,
                },
            );
        }
    }

    fn push(&mut self, trail: &[&'a Directory], book: Book<'a>) {
        let _ = self.source_id;
        self.entries.push(BookEntry {
            trail: trail.to_vec(),
            book,
        });
    }
}

fn build_book(source_id: &str, entry: BookEntry<'_>, probe_audio: bool) -> ScannedBook {
    build_book_ref(source_id, &entry, probe_audio)
}

fn build_book_ref(source_id: &str, entry: &BookEntry<'_>, probe_audio: bool) -> ScannedBook {
    let trail = &entry.trail;
    let book = &entry.book;
    let dir = *trail.last().unwrap();
    let relative_dir = trail
        .iter()
        .skip(1)
        .map(|dir| dir.name.as_str())
        .collect::<Vec<_>>()
        .join("/");
    let first_file = book.tracks[0].file;
    let single = book.tracks.len() == 1;
    let book_path = if book.owned {
        relative_dir.clone()
    } else {
        join(&relative_dir, first_file.name())
    };
    let path_for = |file: &FileHandle, parent: &str| {
        file.path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| join(parent, file.name()))
    };
    let sibling_files = book
        .sibling
        .map_or(&[][..], |sibling| sibling.files.as_slice());
    let stem_hint = if !book.owned && single {
        Some(stem(first_file))
    } else {
        None
    };
    let cover = sidecar::cover(&[sibling_files, &dir.files], stem_hint);
    let cover_uri = cover.and_then(|file| file.uri().map(str::to_owned));
    let cover_path = cover.map(|file| {
        let parent = book
            .sibling
            .filter(|_| sibling_files.iter().any(|entry| std::ptr::eq(file, entry)))
            .map_or_else(
                || relative_dir.clone(),
                |sibling| join(&relative_dir, &sibling.name),
            );
        path_for(file, &parent)
    });

    let mut meta = sidecar::book(&[sibling_files, &dir.files]);
    let mut probes: Vec<_> = book
        .tracks
        .iter()
        .map(|track| {
            let probed = if probe_audio {
                probe::track(track.file)
            } else {
                TrackProbe::default()
            };
            (*track, probed)
        })
        .collect();
    probes.sort_by_key(|(track, probe)| order(track, probe));
    let has_embedded_cover = probes.iter().any(|(_, probe)| probe.has_cover);
    let measured_duration = probes
        .iter()
        .map(|(_, probe)| probe.metadata.duration)
        .sum::<f64>();
    let duration = if measured_duration > 0.0 {
        measured_duration
    } else {
        meta.duration.max(
            meta.chapters
                .iter()
                .chain(
                    probes
                        .iter()
                        .flat_map(|(_, track)| &track.metadata.chapters),
                )
                .map(|chapter| chapter.end)
                .fold(0.0, f64::max),
        )
    };
    let mut offset = 0.0;
    let mut track_chapters = Vec::new();
    let mut tracks = Vec::with_capacity(probes.len());
    let added_at = probes
        .iter()
        .filter_map(|(track, _)| timestamp(track.file))
        .max()
        .unwrap_or_default();
    for (track, mut probe) in probes {
        let track_duration = if single {
            duration
        } else {
            probe.metadata.duration
        };
        let title = if probe.metadata.title.is_empty() {
            layout::track_title(stem(track.file)).to_owned()
        } else {
            probe.metadata.title.clone()
        };
        let parent = track.subdirectory.map_or_else(
            || relative_dir.clone(),
            |subdir| join(&relative_dir, subdir),
        );
        tracks.push(LocalTrack {
            path: path_for(track.file, &parent),
            uri: track.file.uri().map(str::to_owned),
            title: title.clone(),
            start_offset: offset,
            duration: track_duration,
            file_size: track.file.size(),
            modified_ms: track.file.modified_ms(),
            playable: if probe_audio { probe.playable } else { None },
            handle: track.file.clone(),
        });
        if single {
            track_chapters = std::mem::take(&mut probe.metadata.chapters);
            if probe.metadata.title.is_empty() || (book.owned && !probe.album.is_empty()) {
                probe.metadata.title = probe.album;
            }
        } else {
            track_chapters.push(LocalChapter {
                id: track_chapters.len() as u32,
                start: offset,
                end: offset + track_duration,
                title,
            });
            probe.metadata.title = probe.album;
            probe.metadata.chapters.clear();
        }
        probe.metadata.duration = 0.0;
        meta.fill(probe.metadata);
        offset += track_duration;
    }

    let (ancestors, path) = inferred(trail, book);
    meta.fill(ancestors);
    meta.fill(path);
    let mut chapters = probe::finish_chapters(std::mem::take(&mut meta.chapters), duration);
    if chapters.is_empty() {
        chapters = if single {
            probe::finish_chapters(track_chapters, duration)
        } else {
            track_chapters
        };
    }
    let series = meta.series_label();
    let fingerprint = compute_fingerprint(&tracks, cover_path.as_deref(), cover);
    ScannedBook {
        id: stable_id(source_id, &book_path, book.owned),
        source_id: source_id.into(),
        title: meta.title,
        subtitle: meta.subtitle,
        author: meta.author,
        narrator: meta.narrator,
        description: meta.description,
        series,
        genres: meta.genres,
        year: meta.year,
        language: meta.language,
        duration,
        chapters,
        tracks,
        cover_path,
        has_embedded_cover,
        added_at,
        metadata_complete: probe_audio,
        fingerprint,
        cover_uri,
        cover: cover.cloned(),
    }
}

fn collapsed_children(dir: &Directory) -> Option<Vec<Track<'_>>> {
    let bearing: Vec<_> = dir
        .children
        .iter()
        .filter(|child| child.has_audio)
        .collect();
    let audio = bearing.len() == 1 && bearing[0].name.eq_ignore_ascii_case("audio");
    if bearing.is_empty()
        || (!audio
            && bearing
                .iter()
                .any(|child| disc_number(&child.name).is_none()))
    {
        return None;
    }
    if bearing
        .iter()
        .any(|child| child.children.iter().any(|dir| dir.has_audio))
    {
        return None;
    }
    Some(
        bearing
            .into_iter()
            .flat_map(|child| {
                child.audio().map(|file| Track {
                    file,
                    subdirectory: Some(&child.name),
                })
            })
            .collect(),
    )
}

fn inferred(trail: &[&Directory], book: &Book<'_>) -> (Metadata, Metadata) {
    let dir = *trail.last().unwrap();
    let mut ancestors = Metadata::default();
    let logical_dir = if book.owned {
        trail.len().saturating_sub(1)
    } else {
        trail.len()
    };
    for ancestor in trail[..logical_dir].iter().rev().take(2) {
        if ancestors.series.is_empty() {
            ancestors.series = ancestor.series.clone().unwrap_or_default();
        }
        if ancestors.author.is_empty() {
            ancestors.author = ancestor.author.clone().unwrap_or_default();
        }
    }
    let stem = if book.owned
        && (trail.len() > 1 || book.tracks.len() > 1 || book.tracks[0].subdirectory.is_some())
    {
        &dir.name
    } else {
        stem(book.tracks[0].file)
    };
    let seq = sequence(stem);
    let title = seq.as_ref().map_or(stem, |seq| seq.title);
    let position = seq.as_ref().map(|seq| seq.position()).unwrap_or_default();
    let parents = if logical_dir == 0 {
        &[][..]
    } else {
        &trail[1..logical_dir]
    };
    let mut path = Metadata {
        title: title.into(),
        series_position: position.clone(),
        ..Metadata::default()
    };
    match *parents {
        [author, .., series] => {
            path.author = author.name.clone();
            if normalized(&series.name) != normalized(title) {
                path.series = series.name.clone();
            }
        }
        [parent] => {
            if parent.series.is_some() || book.episodes || (!book.owned && seq.is_some()) {
                path.series = parent.name.clone();
            } else if book.owned {
                path.author = parent.name.clone();
            }
        }
        _ => (),
    }
    if !ancestors.series.is_empty() {
        ancestors.series_position = position;
    }
    (ancestors, path)
}

fn order<'a>(track: &Track<'a>, probe: &TrackProbe) -> (u32, u32, &'a str) {
    let (disc, part) = file_order(stem(track.file));
    let disc = track
        .subdirectory
        .and_then(disc_number)
        .or(probe.disc)
        .or(disc)
        .unwrap_or(1);
    (
        disc,
        probe.track.or(part).unwrap_or(u32::MAX),
        track.file.name(),
    )
}

fn stem(file: &FileHandle) -> &str {
    Path::new(file.name())
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or(file.name())
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}

fn stable_id(source: &str, path: &str, owned: bool) -> String {
    let hash = (source.len() as u64)
        .to_le_bytes()
        .into_iter()
        .chain(source.bytes())
        .chain([u8::from(owned)])
        .chain(path.bytes())
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    format!("local-{hash:016x}")
}

fn timestamp(file: &FileHandle) -> Option<u64> {
    if let Some(ms) = file.modified_ms() {
        return Some(ms);
    }
    let info = std::fs::metadata(file.path()?).ok()?;
    let time = info
        .created()
        .or_else(|_| info.modified())
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;
    u64::try_from(time.as_millis()).ok()
}

fn compute_fingerprint(
    tracks: &[LocalTrack],
    cover_path: Option<&str>,
    cover: Option<&FileHandle>,
) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    };
    // Schema bump for stem-matched covers & fingerprint v1.
    feed(b"fp-v1\0");
    let mut track_keys: Vec<(&str, Option<u64>, Option<u64>)> = tracks
        .iter()
        .map(|t| (t.path.as_str(), t.file_size, t.modified_ms))
        .collect();
    track_keys.sort_by(|a, b| a.0.cmp(b.0));
    for (path, size, mtime) in track_keys {
        feed(path.as_bytes());
        feed(&[0]);
        feed(&size.unwrap_or(0).to_le_bytes());
        feed(&mtime.unwrap_or(0).to_le_bytes());
    }
    if let Some(cp) = cover_path {
        feed(b"cover:");
        feed(cp.as_bytes());
    }
    if let Some(c) = cover {
        feed(&c.size().unwrap_or(0).to_le_bytes());
        feed(&c.modified_ms().unwrap_or(0).to_le_bytes());
    }
    if hash == 0 { 1 } else { hash }
}

pub(super) fn read_limited(file: &FileHandle, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.reader()
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}
