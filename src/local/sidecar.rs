use hobel::FileHandle;
use serde_json::Value;

use super::{LocalChapter, scan::read_limited};

const SIDECAR_LIMIT: usize = 4 * 1024 * 1024;
const COVERS: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "cover.webp",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "folder.webp",
];

#[derive(Default)]
pub(super) struct Metadata {
    pub title: String,
    pub subtitle: String,
    pub author: String,
    pub narrator: String,
    pub description: String,
    pub series: String,
    pub series_position: String,
    pub genres: Vec<String>,
    pub year: String,
    pub language: String,
    pub duration: f64,
    pub chapters: Vec<LocalChapter>,
}

impl Metadata {
    pub fn fill(&mut self, fallback: Self) {
        prefer(&mut self.title, fallback.title);
        prefer(&mut self.subtitle, fallback.subtitle);
        prefer(&mut self.author, fallback.author);
        prefer(&mut self.narrator, fallback.narrator);
        prefer(&mut self.description, fallback.description);
        if self.series.is_empty() {
            self.series = fallback.series;
            prefer(&mut self.series_position, fallback.series_position);
        } else if fallback.series.is_empty()
            || super::layout::normalized(&self.series)
                == super::layout::normalized(&fallback.series)
        {
            prefer(&mut self.series_position, fallback.series_position);
        }
        prefer(&mut self.year, fallback.year);
        prefer(&mut self.language, fallback.language);
        if self.genres.is_empty() {
            self.genres = fallback.genres;
        }
        if self.duration == 0.0 {
            self.duration = fallback.duration;
        }
        if self.chapters.is_empty() {
            self.chapters = fallback.chapters;
        }
    }

    pub fn series_label(&self) -> String {
        let position = self.series_position.trim_start_matches('#').trim();
        if self.series.is_empty() || position.is_empty() || position.parse::<f64>() == Ok(0.0) {
            return self.series.clone();
        }
        format!("{} #{position}", self.series)
    }
}

fn prefer(field: &mut String, fallback: String) {
    if field.is_empty() {
        *field = fallback;
    }
}

pub(super) fn book_marker(name: &str) -> bool {
    sidecar_name(name, "metadata", "json").is_some()
        || sidecar_name(name, "audiobook", "nfo").is_some()
}

pub(super) fn book(directories: &[&[FileHandle]]) -> Metadata {
    let load = |base, ext, parse: fn(&str) -> Option<Metadata>| {
        for files in directories {
            for localized in [false, true] {
                if let Some(meta) = files
                    .iter()
                    .filter(|file| sidecar_name(file.name(), base, ext) == Some(localized))
                    .find_map(|file| parse(&read_text(file)?))
                {
                    return meta;
                }
            }
        }
        Metadata::default()
    };
    let mut meta = load("metadata", "json", parse_json);
    meta.fill(load("audiobook", "nfo", parse_nfo));
    meta
}

/// Every file whose contents can change what `book` returns for these directories.
pub(super) fn book_files<'a>(directories: &[&'a [FileHandle]]) -> Vec<&'a FileHandle> {
    directories
        .iter()
        .flat_map(|files| files.iter())
        .filter(|file| book_marker(file.name()))
        .collect()
}

pub(super) fn named_file<'a>(files: &'a [FileHandle], name: &str) -> Option<&'a FileHandle> {
    files
        .iter()
        .find(|file| file.name().eq_ignore_ascii_case(name))
}

pub(super) fn named_nfo(files: &[FileHandle], name: &str, fields: &[&str]) -> Option<String> {
    let text = read_text(named_file(files, name)?)?;
    let doc = roxmltree::Document::parse(&text).ok()?;
    let result = xml_one(doc.root_element(), fields);
    (!result.is_empty()).then_some(result)
}

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp"];

pub(super) fn cover<'a>(
    directories: &[&'a [FileHandle]],
    stem_match: Option<&str>,
) -> Option<&'a FileHandle> {
    if let Some(stem) = stem_match
        && !stem.is_empty()
    {
        for files in directories {
            for ext in IMAGE_EXTS {
                if let Some(file) = files.iter().find(|file| {
                    let Some((base, suffix)) = file.name().rsplit_once('.') else {
                        return false;
                    };
                    suffix.eq_ignore_ascii_case(ext) && base.eq_ignore_ascii_case(stem)
                }) {
                    return Some(file);
                }
            }
        }
    }
    COVERS.iter().find_map(|name| {
        directories
            .iter()
            .flat_map(|files| files.iter())
            .find(|file| file.name().eq_ignore_ascii_case(name))
    })
}

fn sidecar_name(name: &str, base: &str, ext: &str) -> Option<bool> {
    let name = name.to_ascii_lowercase();
    let (prefix, suffix) = name.rsplit_once('.')?;
    if suffix != ext {
        return None;
    }
    if prefix == base {
        return Some(false);
    }
    let lang = prefix.strip_prefix(base)?.strip_prefix('.')?;
    (!lang.is_empty()
        && lang
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(true)
}

fn read_text(file: &FileHandle) -> Option<String> {
    let mut text = String::from_utf8(read_limited(file, SIDECAR_LIMIT)?).ok()?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Some(text)
}

fn parse_json(text: &str) -> Option<Metadata> {
    let value: Value = serde_json::from_str(text).ok()?;
    let mut meta = Metadata::default();
    let layers = [
        &value,
        &value["metadata"],
        &value["media"]["metadata"],
        &value["media"],
    ];
    for layer in layers
        .into_iter()
        .chain(layers.iter().map(|layer| &layer["audnexus"]))
    {
        if !layer.is_object() {
            continue;
        }
        meta.fill(json_metadata(layer));
    }
    value.is_object().then_some(meta)
}

fn json_metadata(value: &Value) -> Metadata {
    let field = |keys: &[&str]| json_field(value, keys);
    let (series, series_position) = json_series(&value["series"])
        .or_else(|| json_series(&value["seriesPrimary"]))
        .unwrap_or_default();
    let series_position = if series_position.is_empty() {
        field(&[
            "seriesPosition",
            "series_position",
            "series-part",
            "seriesSequence",
        ])
    } else {
        series_position
    };
    let minutes = ["runtime_minutes", "runtimeLengthMin"]
        .into_iter()
        .find_map(|key| number(&value[key]))
        .unwrap_or(0.0);
    let duration = if minutes > 0.0 {
        minutes * 60.0
    } else {
        number(&value["duration"]).unwrap_or(0.0)
    };

    Metadata {
        title: field(&["title"]),
        subtitle: field(&["subtitle"]),
        author: json_names(value, &["authors", "author", "authorName"]).join(", "),
        narrator: json_names(value, &["narrators", "narrator", "narratorName"]).join(", "),
        description: strip_html(&field(&["summary", "description"])),
        series,
        series_position,
        genres: json_names(value, &["genres", "genre"]),
        language: field(&["language"]),
        year: year(&field(&[
            "release_date",
            "releaseDate",
            "publishedYear",
            "year",
        ])),
        duration: duration.is_finite().then_some(duration).unwrap_or(0.0),
        chapters: value["chapters"]
            .as_array()
            .map(|items| items.iter().filter_map(json_chapter).collect())
            .unwrap_or_default(),
    }
}

fn json_field(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| scalar(&value[key]))
        .unwrap_or_default()
}

fn scalar(value: &Value) -> Option<String> {
    let text = if let Some(text) = value.as_str() {
        text.trim().to_owned()
    } else {
        value.as_number()?.to_string()
    };
    (!text.is_empty()).then_some(text)
}

fn json_names(value: &Value, keys: &[&str]) -> Vec<String> {
    fn name(value: &Value) -> Option<String> {
        scalar(value).or_else(|| scalar(&value["name"]))
    }
    for key in keys {
        let value = &value[key];
        let names: Vec<_> = match value.as_array() {
            Some(list) => list.iter().filter_map(name).collect(),
            None => name(value).into_iter().collect(),
        };
        if !names.is_empty() {
            return names;
        }
    }
    Vec::new()
}

fn json_series(value: &Value) -> Option<(String, String)> {
    if let Some(items) = value.as_array() {
        return items
            .iter()
            .find_map(|item| (!item.is_array()).then(|| json_series(item)).flatten());
    }
    if let Some(name) = value.as_str() {
        let pair = series_parts(name);
        return (!pair.0.is_empty()).then_some(pair);
    }
    let title = json_field(value, &["title", "name"]);
    (!title.is_empty()).then(|| (title, json_field(value, &["sequence", "position"])))
}

pub(super) fn series_parts(label: &str) -> (String, String) {
    if let Some((name, position)) = label.rsplit_once(" #")
        && position.starts_with(|c: char| c.is_ascii_digit())
    {
        return (name.trim().into(), position.trim().into());
    }
    (label.trim().into(), String::new())
}

fn json_chapter(value: &Value) -> Option<LocalChapter> {
    let time = |keys: &[&str]| keys.iter().find_map(|key| number(&value[key]));
    let start = time(&["start", "startTime", "start_time", "startOffset"])
        .or_else(|| time(&["startOffsetMs", "start_offset_ms"]).map(|ms| ms / 1000.0))?;
    let end = time(&["end", "endTime", "end_time", "endOffset"])
        .or_else(|| time(&["endOffsetMs", "end_offset_ms"]).map(|ms| ms / 1000.0))
        .or_else(|| time(&["lengthMs", "length_ms"]).map(|ms| start + ms / 1000.0))
        .unwrap_or(start);
    Some(LocalChapter {
        id: 0,
        start,
        end,
        title: json_field(value, &["title", "name"]),
    })
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
}

fn parse_nfo(text: &str) -> Option<Metadata> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    let field = |keys: &[&str]| xml_one(root, keys);
    let names = |key| {
        root.children()
            .filter(|n| n.has_tag_name(key))
            .map(xml_text)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
    };
    let (series, position) = series_parts(&field(&["series"]));
    let explicit_position = field(&["seriesposition", "series_position", "series-part"]);
    Some(Metadata {
        title: field(&["title"]),
        subtitle: field(&["subtitle"]),
        author: names("author").join(", "),
        narrator: names("narrator").join(", "),
        description: strip_html(&field(&["plot", "description"])),
        series,
        series_position: if explicit_position.is_empty() {
            position
        } else {
            explicit_position
        },
        genres: names("genre"),
        language: field(&["language"]),
        year: year(&field(&["year"])),
        ..Metadata::default()
    })
}

fn xml_one(root: roxmltree::Node<'_, '_>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| {
            root.children()
                .filter(|n| n.has_tag_name(*key))
                .map(xml_text)
                .find(|s| !s.is_empty())
        })
        .unwrap_or_default()
}

fn xml_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(roxmltree::Node::is_text)
        .filter_map(|text| text.text())
        .collect::<String>()
        .trim()
        .into()
}

pub(super) fn year(value: &str) -> String {
    value
        .as_bytes()
        .windows(4)
        .find(|bytes| bytes.iter().all(u8::is_ascii_digit))
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .unwrap_or_default()
        .into()
}

pub(super) fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '<'
            && rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')
            && let Some((tag, tail)) = rest.split_once('>')
        {
            let name = tag
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default();
            if ["p", "br", "div", "li"]
                .iter()
                .any(|block| name.eq_ignore_ascii_case(block))
            {
                out.push(' ');
            }
            rest = tail;
            continue;
        }
        if c == '&'
            && let Some((index, _)) = rest.char_indices().take(13).find(|(_, ch)| *ch == ';')
            && let (entity, tail) = rest.split_at(index)
            && let Some(ch) = entity_char(entity)
        {
            out.push(ch);
            rest = &tail[1..];
            continue;
        }
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn entity_char(entity: &str) -> Option<char> {
    Some(match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        value => {
            let number = if let Some(hex) = value.strip_prefix("#x") {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                value.strip_prefix('#')?.parse().ok()?
            };
            char::from_u32(number)?
        }
    })
}
