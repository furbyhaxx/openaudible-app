use std::io::Read;

use hobel::FileHandle;

use super::probe::{COVER_LIMIT, TrackProbe, tag_number};
use super::sidecar::{series_parts, strip_html, year};

const HEADER: u128 = 0x6cce6200aa00d9a6_11cf_668e_75b22630;
const FILE_PROPERTIES: u128 = 0x6553200cc000e48e_11cf_a947_8cabdca1;
const CONTENT: u128 = 0x6cce6200aa00d9a6_11cf_668e_75b22633;
const EXTENDED_CONTENT: u128 = 0x50a85ec9a000f097_11d2_e307_d2d0a440;
const HEADER_EXTENSION: u128 = 0x6553200cc000e38e_11cf_a92e_5fbf03b5;
const METADATA: u128 = 0xca4cfa448caa6784_4877_5baf_c5f8cbea;
const METADATA_LIBRARY: u128 = 0x5470454e131d41a1_49d1_9498_44231c94;
const HEADER_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Header<'a> {
    probe: TrackProbe,
    cover: Option<(&'a [u8], bool)>,
}

pub(super) fn probe(file: &FileHandle) -> Option<TrackProbe> {
    let data = header_bytes(file)?;
    let header = parse(&data);
    Some(TrackProbe {
        has_cover: header.cover.is_some(),
        ..header.probe
    })
}

pub(super) fn cover(file: &FileHandle) -> Option<Vec<u8>> {
    let data = header_bytes(file)?;
    parse(&data).cover.map(|(bytes, _)| bytes.to_vec())
}

fn header_bytes(file: &FileHandle) -> Option<Vec<u8>> {
    let mut input = file.reader().ok()?;
    let mut header = [0; 30];
    input.read_exact(&mut header).ok()?;
    if u128::from_le_bytes(header[..16].try_into().ok()?) != HEADER {
        return None;
    }
    let len = u64::from_le_bytes(header[16..24].try_into().ok()?).checked_sub(30)?;
    if len > HEADER_LIMIT as u64 {
        return None;
    }
    let mut data = Vec::new();
    input.take(len).read_to_end(&mut data).ok()?;
    (data.len() as u64 == len).then_some(data)
}

fn parse(data: &[u8]) -> Header<'_> {
    let mut result = Header::default();
    objects(data, false, &mut result);
    result
}

fn objects<'a>(mut bytes: &'a [u8], extended: bool, result: &mut Header<'a>) {
    while let Some((guid, payload)) = object(&mut bytes) {
        match guid {
            FILE_PROPERTIES if payload.len() >= 64 => {
                let play = u64::from_le_bytes(payload[40..48].try_into().unwrap());
                let preroll = u64::from_le_bytes(payload[56..64].try_into().unwrap());
                result.probe.metadata.duration =
                    play.saturating_sub(preroll.saturating_mul(10_000)) as f64 / 10_000_000.0;
            }
            CONTENT => {
                content(payload, result);
            }
            EXTENDED_CONTENT => {
                descriptors(payload, false, result);
            }
            METADATA | METADATA_LIBRARY if extended => {
                descriptors(payload, true, result);
            }
            HEADER_EXTENSION if !extended && payload.len() >= 22 => {
                let size = u32::from_le_bytes(payload[18..22].try_into().unwrap()) as usize;
                if let Some(data) = payload[22..].get(..size) {
                    objects(data, true, result);
                }
            }
            _ => (),
        }
    }
}

fn object<'a>(bytes: &mut &'a [u8]) -> Option<(u128, &'a [u8])> {
    let id = u128::from_le_bytes(take(bytes, 16)?.try_into().ok()?);
    let len = usize::try_from(u64::from_le_bytes(take(bytes, 8)?.try_into().ok()?)).ok()?;
    Some((id, take(bytes, len.checked_sub(24)?)?))
}

fn content(mut bytes: &[u8], result: &mut Header<'_>) -> Option<()> {
    let mut lengths = [0; 5];
    for length in &mut lengths {
        *length = usize::from(read_u16(&mut bytes)?);
    }
    let [title, author, copyright, description, _] = lengths;
    let title = utf16(take(&mut bytes, title)?);
    let author = utf16(take(&mut bytes, author)?);
    take(&mut bytes, copyright)?;
    let description = strip_html(&utf16(take(&mut bytes, description)?));
    let meta = &mut result.probe.metadata;
    if meta.title.is_empty() {
        meta.title = title;
    }
    if meta.author.is_empty() {
        meta.author = author;
    }
    if meta.description.is_empty() {
        meta.description = description;
    }
    Some(())
}

fn descriptors<'a>(mut bytes: &'a [u8], extended: bool, result: &mut Header<'a>) -> Option<()> {
    for _ in 0..read_u16(&mut bytes)? {
        let (name, kind, size) = if extended {
            take(&mut bytes, 4)?;
            let name_len = usize::from(read_u16(&mut bytes)?);
            let kind = read_u16(&mut bytes)?;
            let size = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().ok()?) as usize;
            (utf16(take(&mut bytes, name_len)?), kind, size)
        } else {
            let name_len = usize::from(read_u16(&mut bytes)?);
            let name = utf16(take(&mut bytes, name_len)?);
            let kind = read_u16(&mut bytes)?;
            (name, kind, usize::from(read_u16(&mut bytes)?))
        };
        let data = take(&mut bytes, size)?;
        if kind == 1 && name.eq_ignore_ascii_case("WM/Picture") {
            if let Some((picture, front)) = picture(data)
                && (result.cover.is_none()
                    || front && result.cover.is_some_and(|(_, front)| !front))
            {
                result.cover = Some((picture, front));
            }
            continue;
        }
        if let Some(value) = descriptor_value(kind, data).filter(|value| !value.is_empty()) {
            apply(&mut result.probe, &name, value);
        }
    }
    Some(())
}

fn descriptor_value(kind: u16, data: &[u8]) -> Option<String> {
    Some(match kind {
        0 => utf16(data),
        3 => u32::from_le_bytes(data.try_into().ok()?).to_string(),
        4 => u64::from_le_bytes(data.try_into().ok()?).to_string(),
        5 => u16::from_le_bytes(data.try_into().ok()?).to_string(),
        _ => return None,
    })
}

fn apply(probe: &mut TrackProbe, name: &str, value: String) {
    let meta = &mut probe.metadata;
    match name.to_ascii_lowercase().trim_start_matches("wm/") {
        "title" => meta.title = value,
        "subtitle" => meta.subtitle = value,
        "albumtitle" => probe.album = value,
        "albumartist" => meta.author = value,
        "author" if meta.author.is_empty() => meta.author = value,
        "narrator" => meta.narrator = value,
        "composer" if meta.narrator.is_empty() => meta.narrator = value,
        "year" | "date" => meta.year = year(&value),
        "language" => meta.language = value,
        "description" | "comment" => meta.description = strip_html(&value),
        "genre" => meta.genres.push(value),
        "series" => {
            let (name, position) = series_parts(&value);
            meta.series = name;
            if !position.is_empty() && meta.series_position.is_empty() {
                meta.series_position = position;
            }
        }
        "series-part" | "seriesposition" => meta.series_position = value,
        "partofset" => probe.disc = tag_number(&value),
        "tracknumber" => probe.track = tag_number(&value),
        _ => (),
    }
}

fn picture(mut bytes: &[u8]) -> Option<(&[u8], bool)> {
    let kind = take(&mut bytes, 1)?[0];
    let len = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().ok()?) as usize;
    if !matches!(kind, 0 | 3) || len == 0 || len > COVER_LIMIT {
        return None;
    }
    for _ in 0..2 {
        let end = bytes.chunks_exact(2).position(|word| word == [0, 0])?;
        take(&mut bytes, (end + 1) * 2)?;
    }
    Some((bytes.get(..len)?, kind == 3))
}

fn take<'a>(bytes: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (head, tail) = bytes.split_at_checked(len)?;
    *bytes = tail;
    Some(head)
}

fn read_u16(bytes: &mut &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(take(bytes, 2)?.try_into().ok()?))
}

fn utf16(bytes: &[u8]) -> String {
    char::decode_utf16(
        bytes
            .chunks_exact(2)
            .map(|word| u16::from_le_bytes([word[0], word[1]])),
    )
    .map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER))
    .collect::<String>()
    .trim_end_matches('\0')
    .trim()
    .into()
}
