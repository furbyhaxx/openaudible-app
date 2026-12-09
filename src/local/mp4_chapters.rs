use std::io::{Read, Seek, SeekFrom};

use super::LocalChapter;

const TABLE_LIMIT: u64 = 4 * 1024 * 1024;
const SAMPLE_LIMIT: usize = 65_536;

type Input<'a> = &'a mut (dyn ReadSeek + 'a);

pub(super) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    start: u64,
    end: u64,
}

#[derive(Default)]
pub(super) struct Info {
    pub chapters: Vec<LocalChapter>,
    pub front_loaded: bool,
}

pub(super) fn read(input: Input<'_>, len: Option<u64>) -> Info {
    let Some((moov, front_loaded)) = movie(input, len) else {
        return Info::default();
    };
    let children = children(input, moov);
    let nero = find(&children, b"udta")
        .and_then(|udta| child(input, udta, b"chpl"))
        .or_else(|| find(&children, b"chpl"))
        .and_then(|atom| payload(input, atom))
        .and_then(|data| nero(&data))
        .unwrap_or_default();
    let qt = quicktime(input, &children, len).unwrap_or_default();
    // Nero's one-byte count truncates long books at 255 chapters.
    let chapters = if qt.len() >= nero.len() { qt } else { nero };
    Info {
        chapters,
        front_loaded,
    }
}

pub(super) fn front_loaded(input: Input<'_>, len: Option<u64>) -> bool {
    movie(input, len).is_some_and(|(_, front_loaded)| front_loaded)
}

fn movie(input: Input<'_>, len: Option<u64>) -> Option<(Atom, bool)> {
    let end = len.unwrap_or(u64::MAX);
    let mut pos = 0;
    let mut front_loaded = true;
    while let Some(atom) = atom_at(input, pos, end) {
        if &atom.kind == b"moov" {
            return Some((atom, front_loaded));
        }
        if &atom.kind == b"mdat" {
            front_loaded = false;
        }
        pos = atom.end;
    }
    None
}

fn children(input: Input<'_>, parent: Atom) -> Vec<Atom> {
    let mut out = Vec::new();
    let mut pos = parent.start;
    while let Some(atom) = atom_at(input, pos, parent.end) {
        pos = atom.end;
        out.push(atom);
    }
    out
}

fn child(input: Input<'_>, parent: Atom, kind: &[u8; 4]) -> Option<Atom> {
    let mut pos = parent.start;
    while let Some(atom) = atom_at(input, pos, parent.end) {
        if &atom.kind == kind {
            return Some(atom);
        }
        pos = atom.end;
    }
    None
}

fn find(atoms: &[Atom], kind: &[u8; 4]) -> Option<Atom> {
    atoms.iter().find(|atom| &atom.kind == kind).copied()
}

fn atom_at(input: Input<'_>, pos: u64, end: u64) -> Option<Atom> {
    if end.checked_sub(pos)? < 8 {
        return None;
    }
    input.seek(SeekFrom::Start(pos)).ok()?;
    let mut header = [0; 8];
    input.read_exact(&mut header).ok()?;
    let (size, header_len) = match u32_at(&header, 0)? {
        0 => (end - pos, 8),
        1 => {
            if end - pos < 16 {
                return None;
            }
            let mut size = [0; 8];
            input.read_exact(&mut size).ok()?;
            (u64::from_be_bytes(size), 16)
        }
        size => (u64::from(size), 8),
    };
    (size >= header_len && size <= end - pos).then(|| Atom {
        kind: header[4..].try_into().unwrap(),
        start: pos + header_len,
        end: pos + size,
    })
}

fn payload(input: Input<'_>, atom: Atom) -> Option<Vec<u8>> {
    let size = atom.end - atom.start;
    if size > TABLE_LIMIT {
        return None;
    }
    bytes_at(input, atom.start, size as usize)
}

fn bytes_at(input: Input<'_>, pos: u64, size: usize) -> Option<Vec<u8>> {
    input.seek(SeekFrom::Start(pos)).ok()?;
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn u32_at(bytes: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(pos..)?.first_chunk().copied()?,
    ))
}

fn u64_at(bytes: &[u8], pos: usize) -> Option<u64> {
    Some(u64::from_be_bytes(
        bytes.get(pos..)?.first_chunk().copied()?,
    ))
}

fn nero(bytes: &[u8]) -> Option<Vec<LocalChapter>> {
    let pos = if *bytes.first()? == 0 { 4 } else { 8 };
    let (&count, mut bytes) = bytes.get(pos..)?.split_first()?;
    let mut chapters = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let start = u64_at(bytes, 0)? as f64 / 10_000_000.0;
        let size = usize::from(*bytes.get(8)?);
        let title = decode_title(bytes.get(9..9 + size)?);
        bytes = bytes.get(9 + size..)?;
        chapters.push(LocalChapter {
            id: 0,
            start,
            end: start,
            title,
        });
    }
    Some(chapters)
}

fn quicktime(input: Input<'_>, movie: &[Atom], len: Option<u64>) -> Option<Vec<LocalChapter>> {
    let tracks: Vec<_> = movie
        .iter()
        .copied()
        .filter(|atom| &atom.kind == b"trak")
        .map(|atom| (atom, children(input, atom)))
        .collect();
    let mut references = Vec::new();
    for (_, children) in &tracks {
        if let Some(bytes) = find(children, b"tref")
            .and_then(|tref| child(input, tref, b"chap"))
            .and_then(|atom| payload(input, atom))
        {
            references.extend(bytes.chunks_exact(4).filter_map(|id| u32_at(id, 0)));
        }
    }
    if references.is_empty() {
        return None;
    }
    tracks
        .iter()
        .filter_map(|(_, track)| {
            let tkhd = payload(input, find(track, b"tkhd")?)?;
            let id = u32_at(&tkhd, if *tkhd.first()? == 1 { 20 } else { 12 })?;
            if !references.contains(&id) {
                return None;
            }
            let media = children(input, find(track, b"mdia")?);
            let mdhd = payload(input, find(&media, b"mdhd")?)?;
            let scale = u32_at(&mdhd, if *mdhd.first()? == 1 { 20 } else { 12 })?;
            if scale == 0 {
                return None;
            }
            let table = child(input, find(&media, b"minf")?, b"stbl")?;
            samples(input, table, f64::from(scale), len)
        })
        .max_by_key(Vec::len)
}

fn samples(
    input: Input<'_>,
    table: Atom,
    scale: f64,
    len: Option<u64>,
) -> Option<Vec<LocalChapter>> {
    let atoms = children(input, table);
    let mut read_table = |kind| payload(input, find(&atoms, kind)?);
    let times = read_table(b"stts")?;
    let map = read_table(b"stsc")?;
    let sizes = read_table(b"stsz")?;
    let (offsets, wide) = if let Some(offsets) = read_table(b"co64") {
        (offsets, true)
    } else {
        (read_table(b"stco")?, false)
    };
    let count = u32_at(&sizes, 8)? as usize;
    let fixed = u32_at(&sizes, 4)?;
    if count > SAMPLE_LIMIT {
        return None;
    }
    let mut chapters = Vec::with_capacity(count);
    let mut durations = table_entries(&times, 8)?.flat_map(|row| {
        std::iter::repeat_n(u32_at(row, 4).unwrap(), u32_at(row, 0).unwrap() as usize)
    });
    let mut chunk_map = table_entries(&map, 12)?.peekable();
    let mut samples_per_chunk = 0;
    let mut timestamp = 0_u64;
    for (index, data) in table_entries(&offsets, if wide { 8 } else { 4 })?.enumerate() {
        let chunk = u32::try_from(index + 1).ok()?;
        while chunk_map
            .peek()
            .is_some_and(|row| u32_at(row, 0).unwrap() <= chunk)
        {
            samples_per_chunk = u32_at(chunk_map.next()?, 4)?;
        }
        let mut pos = if wide {
            u64_at(data, 0)?
        } else {
            u64::from(u32_at(data, 0)?)
        };
        for _ in 0..samples_per_chunk {
            let index = chapters.len();
            if index == count {
                return Some(chapters);
            }
            let size = if fixed == 0 {
                u32_at(&sizes, 12 + index * 4)?
            } else {
                fixed
            };
            let limit = pos.checked_add(u64::from(size))?;
            if len.is_some_and(|len| limit > len) {
                return None;
            }
            let title = sample_title(input, pos, size)?;
            let start = timestamp as f64 / scale;
            timestamp = timestamp.checked_add(u64::from(durations.next()?))?;
            chapters.push(LocalChapter {
                id: 0,
                start,
                end: timestamp as f64 / scale,
                title,
            });
            pos = limit;
        }
    }
    (chapters.len() == count).then_some(chapters)
}

fn table_entries(bytes: &[u8], width: usize) -> Option<std::slice::ChunksExact<'_, u8>> {
    let count = u32_at(bytes, 4)? as usize;
    let end = count.checked_mul(width)?.checked_add(8)?;
    Some(bytes.get(8..end)?.chunks_exact(width))
}

fn sample_title(input: Input<'_>, pos: u64, size: u32) -> Option<String> {
    if size < 2 {
        return Some(String::new());
    }
    input.seek(SeekFrom::Start(pos)).ok()?;
    let mut marker = [0; 2];
    input.read_exact(&mut marker).ok()?;
    let length = u16::from_be_bytes(marker);
    if u32::from(length) > size - 2 {
        return None;
    }
    let mut bytes = vec![0; usize::from(length)];
    input.read_exact(&mut bytes).ok()?;
    Some(decode_title(&bytes))
}

fn decode_title(bytes: &[u8]) -> String {
    if let Some(rest) = bytes
        .strip_prefix(&[0xfe, 0xff])
        .or_else(|| bytes.strip_prefix(&[0xff, 0xfe]))
    {
        let chars: Vec<_> = rest
            .chunks_exact(2)
            .map(|ch| {
                let word = [ch[0], ch[1]];
                if bytes[0] == 0xfe {
                    u16::from_be_bytes(word)
                } else {
                    u16::from_le_bytes(word)
                }
            })
            .collect();
        return String::from_utf16_lossy(&chars)
            .trim_matches('\0')
            .trim()
            .into();
    }
    String::from_utf8_lossy(bytes)
        .trim_matches('\0')
        .trim()
        .into()
}
