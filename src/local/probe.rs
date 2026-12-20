use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hobel::FileHandle;
use symphonia::core::codecs::CODEC_TYPE_NULL;
use symphonia::core::errors::Error as DemuxError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{
    Limit, MetadataOptions, MetadataRevision, StandardTagKey, StandardVisualKey, Value, Visual,
};
use symphonia::core::probe::{Hint, ProbeResult};

use super::LocalChapter;
use super::sidecar::{Metadata, series_parts, strip_html, year};
use super::{asf, mp4_chapters};

pub(super) const COVER_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(super) struct TrackProbe {
    pub metadata: Metadata,
    pub album: String,
    pub disc: Option<u32>,
    pub track: Option<u32>,
    pub has_cover: bool,
    /// `Some(false)` only after a reliable read proved the file holds no audio. `None` when the
    /// file could not be read reliably (unavailable provider, permission, short or failed read).
    pub playable: Option<bool>,
}

pub(super) fn track(file: &FileHandle) -> TrackProbe {
    if is_wma(file) {
        return asf::probe(file);
    }
    let mp4 = file.extension().is_some_and(|ext| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "m4b" | "m4a" | "mp4" | "alac"
        )
    });
    let mut book = TrackProbe::default();
    let opened = if mp4 && let Ok(mut reader) = open(file) {
        let len = reader.byte_len();
        let info = mp4_chapters::read(&mut reader, len);
        book.metadata.chapters = info.chapters;
        demux(file, info.front_loaded)
    } else {
        demux(file, false)
    };
    match opened {
        Ok(mut demuxed) => {
            let audio = has_audio(&demuxed.result);
            inspect(&mut demuxed.result, &mut book);
            book.playable = (audio || !demuxed.faulted()).then_some(audio);
        }
        Err(ProbeMiss::NotAudio) => book.playable = Some(false),
        Err(ProbeMiss::Unopened) => {}
    }
    book
}

fn inspect(result: &mut ProbeResult, book: &mut TrackProbe) {
    let mut tags = Vec::new();
    if let Some(rev) = result.format.metadata().skip_to_latest() {
        tags.extend_from_slice(rev.tags());
        book.has_cover |= best_cover(rev).is_some();
    }
    if let Some(mut meta) = result.metadata.get()
        && let Some(rev) = meta.skip_to_latest()
    {
        tags.extend_from_slice(rev.tags());
        book.has_cover |= best_cover(rev).is_some();
    }
    let std = |key| {
        tags.iter()
            .filter(|tag| tag.std_key == Some(key))
            .find_map(|tag| text(&tag.value))
    };
    let custom = |keys: &[&str]| {
        tags.iter().find_map(|tag| {
            let key = tag
                .key
                .rsplit(':')
                .next()?
                .trim()
                .to_ascii_lowercase()
                .replace(['_', ' '], "-");
            keys.contains(&key.as_str())
                .then(|| text(&tag.value))
                .flatten()
        })
    };
    use StandardTagKey as Key;
    let (series, pos) = series_parts(
        &custom(&["series"])
            .or_else(|| std(Key::ContentGroup))
            .unwrap_or_default(),
    );
    book.album = std(Key::Album).unwrap_or_default();
    book.disc = std(Key::DiscNumber).and_then(|v| tag_number(&v));
    book.track = std(Key::TrackNumber).and_then(|v| tag_number(&v));
    let duration = result
        .format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .and_then(|track| {
            let params = &track.codec_params;
            let frames = params.n_frames?;
            if let Some(base) = params.time_base {
                let time = base.calc_time(frames);
                Some(time.seconds as f64 + time.frac)
            } else {
                let rate = params.sample_rate?.max(1);
                Some(frames as f64 / f64::from(rate))
            }
        })
        .unwrap_or(0.0);
    let tags = Metadata {
        title: std(Key::TrackTitle).unwrap_or_default(),
        subtitle: std(Key::TrackSubtitle).unwrap_or_default(),
        author: custom(&["author"])
            .or_else(|| std(Key::AlbumArtist))
            .or_else(|| std(Key::Artist))
            .unwrap_or_default(),
        narrator: custom(&["narrator", "narrators", "read-by"])
            .or_else(|| std(Key::Composer))
            .or_else(|| std(Key::Writer))
            .unwrap_or_default(),
        description: strip_html(
            &std(Key::Description)
                .or_else(|| std(Key::Comment))
                .unwrap_or_default(),
        ),
        series,
        series_position: custom(&[
            "series-part",
            "series-position",
            "seriespart",
            "seriesposition",
        ])
        .unwrap_or(pos),
        genres: tags
            .iter()
            .filter(|tag| tag.std_key == Some(Key::Genre))
            .filter_map(|tag| text(&tag.value))
            .collect(),
        language: custom(&["language"])
            .or_else(|| std(Key::Language))
            .unwrap_or_default(),
        year: year(
            &std(Key::Date)
                .or_else(|| std(Key::ReleaseDate))
                .unwrap_or_default(),
        ),
        duration,
        chapters: Vec::new(),
    };
    book.metadata.fill(tags);
}

fn text(value: &Value) -> Option<String> {
    if matches!(value, Value::Binary(_) | Value::Flag) {
        return None;
    }
    let val = value.to_string();
    let val = val.trim_matches(['\0', ' ', '\t', '\r', '\n']);
    (!val.is_empty()).then(|| val.to_owned())
}

pub(super) fn tag_number(value: &str) -> Option<u32> {
    value
        .split('/')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0)
}

pub(super) fn embedded_cover(file: &FileHandle) -> Option<Vec<u8>> {
    if is_wma(file)
        && let Some(cover) = asf::cover(file)
    {
        return Some(cover);
    }
    let mp4 = file.extension().is_some_and(|ext| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "m4b" | "m4a" | "mp4" | "alac"
        )
    });
    let front_loaded = file.path().is_none()
        && mp4
        && open(file).is_ok_and(|mut input| {
            let len = input.byte_len();
            mp4_chapters::front_loaded(&mut input, len)
        });
    let mut result = demux(file, front_loaded).ok()?.result;
    let mut format_meta = result.format.metadata();
    let meta = format_meta.skip_to_latest().and_then(best_cover);
    let mut probe_meta = result.metadata.get();
    let probe = probe_meta
        .as_mut()
        .and_then(|meta| meta.skip_to_latest())
        .and_then(best_cover);
    [meta, probe]
        .into_iter()
        .flatten()
        .max_by_key(|visual| cover_rank(visual))
        .map(|cover| cover.data.to_vec())
}

fn is_wma(file: &FileHandle) -> bool {
    file.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wma"))
}

fn best_cover(rev: &MetadataRevision) -> Option<&Visual> {
    rev.visuals()
        .iter()
        .filter(|visual| {
            cover_rank(visual) > 0 && !visual.data.is_empty() && visual.data.len() <= COVER_LIMIT
        })
        .max_by_key(|visual| cover_rank(visual))
}

fn cover_rank(visual: &Visual) -> u8 {
    match visual.usage {
        Some(StandardVisualKey::FrontCover) => 2,
        None => 1,
        _ => 0,
    }
}

/// Why a demux attempt produced no result. Only `NotAudio` is a verified negative.
enum ProbeMiss {
    /// The file could not be read reliably, so nothing is known about its content.
    Unopened,
    /// The file was read without I/O faults and no audio container matched.
    NotAudio,
}

struct Demuxed {
    result: ProbeResult,
    fault: Arc<AtomicBool>,
}

impl Demuxed {
    fn faulted(&self) -> bool {
        self.fault.load(Ordering::Relaxed)
    }
}

fn has_audio(result: &ProbeResult) -> bool {
    result
        .format
        .tracks()
        .iter()
        .any(|track| track.codec_params.codec != CODEC_TYPE_NULL)
}

fn demux(file: &FileHandle, front_loaded: bool) -> Result<Demuxed, ProbeMiss> {
    let fault = Arc::new(AtomicBool::new(false));
    let mut media = Source {
        input: open(file).map_err(|_| ProbeMiss::Unopened)?,
        fault: fault.clone(),
    };
    if let Input::Provider(provider) = &mut media.input {
        if front_loaded {
            provider.seekable = false;
        } else if provider.len.is_none() {
            provider
                .seek(SeekFrom::End(0))
                .map_err(|_| ProbeMiss::Unopened)?;
            provider
                .seek(SeekFrom::Start(0))
                .map_err(|_| ProbeMiss::Unopened)?;
        }
    }
    let mut hint = Hint::new();
    if let Some(ext) = file.extension() {
        hint.with_extension(&ext.to_ascii_lowercase());
    }
    if let Some(mime) = file.mime() {
        hint.mime_type(mime);
    }
    let options = MetadataOptions {
        limit_metadata_bytes: Limit::Maximum(COVER_LIMIT),
        limit_visual_bytes: Limit::Maximum(COVER_LIMIT),
    };
    let stream = MediaSourceStream::new(Box::new(media), MediaSourceStreamOptions::default());
    // Symphonia's marker scan swallows read errors and reports "unsupported", so the source
    // records faults itself.
    match symphonia::default::get_probe().format(&hint, stream, &FormatOptions::default(), &options)
    {
        Ok(result) => Ok(Demuxed { result, fault }),
        Err(error) if fault.load(Ordering::Relaxed) || matches!(error, DemuxError::IoError(_)) => {
            Err(ProbeMiss::Unopened)
        }
        Err(_) => Err(ProbeMiss::NotAudio),
    }
}

/// Wraps a reader and remembers whether any read or seek failed.
struct Source {
    input: Input,
    fault: Arc<AtomicBool>,
}

impl Source {
    fn note<T>(&self, result: io::Result<T>) -> io::Result<T> {
        if result.is_err() {
            self.fault.store(true, Ordering::Relaxed);
        }
        result
    }
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = self.input.read(buf);
        self.note(result)
    }
}

impl Seek for Source {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let result = self.input.seek(to);
        self.note(result)
    }
}

impl MediaSource for Source {
    fn is_seekable(&self) -> bool {
        self.input.is_seekable()
    }

    fn byte_len(&self) -> Option<u64> {
        self.input.byte_len()
    }
}

enum Input {
    Path(File),
    Provider(ProviderStream),
}

fn open(file: &FileHandle) -> io::Result<Input> {
    if let Some(path) = file.path() {
        return File::open(path).map(Input::Path);
    }
    Ok(Input::Provider(ProviderStream {
        file: file.clone(),
        reader: Mutex::new(file.reader()?),
        len: file.size(),
        pos: 0,
        seekable: true,
    }))
}

impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Path(file) => file.read(buf),
            Self::Provider(file) => file.read(buf),
        }
    }
}

impl Seek for Input {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Path(file) => file.seek(to),
            Self::Provider(file) => file.seek(to),
        }
    }
}

impl MediaSource for Input {
    fn is_seekable(&self) -> bool {
        match self {
            Self::Path(_) => true,
            Self::Provider(file) => file.seekable,
        }
    }

    fn byte_len(&self) -> Option<u64> {
        match self {
            Self::Path(file) => file.metadata().ok().map(|m| m.len()),
            Self::Provider(file) => file.len,
        }
    }
}

// Hobel's provider readers expose Read, not Seek. Restart only for backward skips; never buffer a book.
struct ProviderStream {
    file: FileHandle,
    reader: Mutex<Box<dyn Read + Send>>,
    len: Option<u64>,
    pos: u64,
    seekable: bool,
}

impl Read for ProviderStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let bytes = self
            .reader
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .read(buf)?;
        if bytes == 0 && !buf.is_empty() && self.len.is_some_and(|len| self.pos < len) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "provider ended before its declared size",
            ));
        }
        self.pos += bytes as u64;
        Ok(bytes)
    }
}

impl Seek for ProviderStream {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(pos) => Some(pos),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
            SeekFrom::End(delta) => {
                if self.len.is_none() {
                    io::copy(self, &mut io::sink())?;
                    self.len = Some(self.pos);
                }
                self.len.and_then(|len| len.checked_add_signed(delta))
            }
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        if target < self.pos {
            let reader = self.file.reader()?;
            *self
                .reader
                .get_mut()
                .unwrap_or_else(|error| error.into_inner()) = reader;
            self.pos = 0;
        }
        if target > self.pos {
            let skip = target - self.pos;
            if io::copy(&mut self.take(skip), &mut io::sink())? != skip {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(self.pos)
    }
}

pub(super) fn finish_chapters(mut chapters: Vec<LocalChapter>, duration: f64) -> Vec<LocalChapter> {
    chapters.retain(|chapter| {
        chapter.start.is_finite()
            && chapter.start >= 0.0
            && (duration == 0.0 || chapter.start < duration)
    });
    chapters.sort_by(|a, b| a.start.total_cmp(&b.start));
    chapters.dedup_by(|a, b| a.start == b.start);
    for index in 0..chapters.len() {
        let boundary = chapters
            .get(index + 1)
            .map(|chapter| chapter.start)
            .or_else(|| (duration > 0.0).then_some(duration));
        let chapter = &mut chapters[index];
        chapter.id = index as u32;
        if chapter.title.is_empty() {
            chapter.title = format!("Chapter {}", index + 1);
        }
        if chapter.end <= chapter.start || !chapter.end.is_finite() {
            chapter.end = boundary.unwrap_or(chapter.start);
        } else if let Some(boundary) = boundary {
            chapter.end = chapter.end.min(boundary);
        }
    }
    chapters
}
