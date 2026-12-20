//! Text folding for search, the release year of a book and the facets of the library filter.

use std::cmp::Ordering;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Book, language};

/// Milliseconds since the Unix epoch.
#[cfg(not(target_arch = "wasm32"))]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Milliseconds since the Unix epoch.
#[cfg(target_arch = "wasm32")]
pub fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// Lowercases `text` and strips diacritics, so "Éric" and "eric" meet.
pub fn fold_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            '\u{300}'..='\u{36f}' => {}
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
            'ď' | 'đ' | 'ð' => out.push('d'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
            'ĥ' | 'ħ' => out.push('h'),
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
            'ĵ' => out.push('j'),
            'ķ' => out.push('k'),
            'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
            'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
            'ŕ' | 'ŗ' | 'ř' => out.push('r'),
            'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
            'ţ' | 'ť' | 'ŧ' => out.push('t'),
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
            'ŵ' => out.push('w'),
            'ý' | 'ÿ' | 'ŷ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'þ' => out.push_str("th"),
            _ => out.push(c),
        }
    }
    out
}

/// The names in a credit line such as "A, B & C".
pub fn people(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ';', '&', '/'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// A named contributor (author or narrator) with an optional server identity.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Contributor {
    pub id: Option<String>,
    pub name: String,
}

/// One series membership for a book, with an optional server identity and sequence number.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct SeriesEntry {
    pub id: Option<String>,
    pub name: String,
    pub sequence: Option<String>,
}

impl SeriesEntry {
    /// Display label such as `"Series #1.5"`, or `"Series"` when unnumbered.
    pub fn display_label(&self) -> String {
        match self
            .sequence
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(seq) => format!("{} #{seq}", self.name),
            None => self.name.clone(),
        }
    }
}

fn clean_id(id: Option<String>) -> Option<String> {
    id.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn dedup_contributors(entries: impl IntoIterator<Item = Contributor>) -> Vec<Contributor> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries {
        let name = entry.name.trim();
        if name.is_empty() {
            continue;
        }
        if seen.insert(fold_text(name)) {
            out.push(Contributor {
                id: clean_id(entry.id),
                name: name.to_owned(),
            });
        }
    }
    out
}

/// Parses one `"Series #1.5"` or `"Series"` entry.
fn parse_series_entry(raw: &str) -> Option<SeriesEntry> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (name, sequence) = match trimmed.rsplit_once(" #") {
        Some((name, seq)) => {
            let name = name.trim();
            let seq = seq.trim();
            if name.is_empty() {
                (trimmed, None)
            } else {
                (name, (!seq.is_empty()).then(|| seq.to_owned()))
            }
        }
        None => (trimmed, None),
    };
    Some(SeriesEntry {
        id: None,
        name: name.to_owned(),
        sequence,
    })
}

/// Parses a display series string (single or comma-separated `"A #1.5, B"`), deduplicating
/// repeated series names while preserving the first non-empty sequence.
pub fn parse_series_string(raw: &str) -> Vec<SeriesEntry> {
    dedup_series(raw.split(',').filter_map(parse_series_entry))
}

fn dedup_series(entries: impl IntoIterator<Item = SeriesEntry>) -> Vec<SeriesEntry> {
    let mut out: Vec<SeriesEntry> = Vec::new();
    let mut index_by_key: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for entry in entries {
        let name = entry.name.trim();
        if name.is_empty() {
            continue;
        }
        let sequence = entry
            .sequence
            .as_deref()
            .map(|s| s.trim().trim_start_matches('#').trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let id = clean_id(entry.id);
        let key = fold_text(name);
        if let Some(&slot) = index_by_key.get(&key) {
            if out[slot].id.is_none() {
                out[slot].id = id;
            }
            if out[slot].sequence.is_none() {
                out[slot].sequence = sequence;
            }
        } else {
            index_by_key.insert(key, out.len());
            out.push(SeriesEntry {
                id,
                name: name.to_owned(),
                sequence,
            });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SeriesSeq<'a> {
    Numeric(f64, &'a str),
    Text(&'a str),
    Missing,
}

fn parse_series_seq(raw: Option<&str>) -> SeriesSeq<'_> {
    let Some(raw) = raw.map(|s| s.trim().trim_start_matches('#').trim()) else {
        return SeriesSeq::Missing;
    };
    if raw.is_empty() {
        return SeriesSeq::Missing;
    }
    if let Ok(n) = raw.parse::<f64>()
        && n.is_finite()
    {
        return SeriesSeq::Numeric(n, raw);
    }
    let num_len = raw
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(raw.len());
    if num_len > 0
        && let Ok(n) = raw[..num_len].parse::<f64>()
        && n.is_finite()
    {
        return SeriesSeq::Numeric(n, raw);
    }
    SeriesSeq::Text(raw)
}

fn compare_seq(a: SeriesSeq<'_>, b: SeriesSeq<'_>) -> Ordering {
    match (a, b) {
        (SeriesSeq::Numeric(na, ra), SeriesSeq::Numeric(nb, rb)) => {
            na.total_cmp(&nb).then_with(|| ra.cmp(rb))
        }
        (SeriesSeq::Numeric(..), _) => Ordering::Less,
        (_, SeriesSeq::Numeric(..)) => Ordering::Greater,
        (SeriesSeq::Text(ta), SeriesSeq::Text(tb)) => {
            fold_text(ta).cmp(&fold_text(tb)).then_with(|| ta.cmp(tb))
        }
        (SeriesSeq::Text(_), SeriesSeq::Missing) => Ordering::Less,
        (SeriesSeq::Missing, SeriesSeq::Text(_)) => Ordering::Greater,
        (SeriesSeq::Missing, SeriesSeq::Missing) => Ordering::Equal,
    }
}

/// Orders two books within `series_name` in reading order: numeric sequence ascending
/// (including fractional volumes like `1.5`), non-numeric labels next, unnumbered volumes last,
/// with folded title and id as deterministic tie-breakers.
pub fn compare_series_books(a: &Book, b: &Book, series_name: &str) -> Ordering {
    let sa = a.series_sequence_for(series_name);
    let sb = b.series_sequence_for(series_name);
    compare_seq(
        parse_series_seq(sa.as_deref()),
        parse_series_seq(sb.as_deref()),
    )
    .then_with(|| fold_text(&a.title).cmp(&fold_text(&b.title)))
    .then_with(|| a.id.cmp(&b.id))
}

impl Book {
    /// The four-digit release year, when the year field holds one.
    pub fn release_year(&self) -> Option<u32> {
        let digits: String = self
            .year
            .trim()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let year: u32 = digits.parse().ok()?;
        (digits.len() == 4 && (1000..=2999).contains(&year)).then_some(year)
    }

    /// Individual authors for this book, preserving server identities when available and
    /// falling back to splitting the display credit string.
    pub fn author_entries(&self) -> Vec<Contributor> {
        if !self.authors.is_empty() {
            let entries = dedup_contributors(self.authors.iter().cloned());
            if !entries.is_empty() {
                return entries;
            }
        }
        dedup_contributors(people(&self.author).map(|name| Contributor {
            id: None,
            name: name.to_owned(),
        }))
    }

    /// Individual narrators for this book, preserving server identities when available and
    /// falling back to splitting the display credit string.
    pub fn narrator_entries(&self) -> Vec<Contributor> {
        if !self.narrators.is_empty() {
            let entries = dedup_contributors(self.narrators.iter().cloned());
            if !entries.is_empty() {
                return entries;
            }
        }
        dedup_contributors(people(&self.narrator).map(|name| Contributor {
            id: None,
            name: name.to_owned(),
        }))
    }

    /// Series memberships for this book, preserving server identities and sequences when
    /// available and falling back to parsing the display series string.
    pub fn series_entries_resolved(&self) -> Vec<SeriesEntry> {
        if !self.series_entries.is_empty() {
            let entries = dedup_series(self.series_entries.iter().cloned());
            if !entries.is_empty() {
                return entries;
            }
        }
        parse_series_string(&self.series)
    }

    /// Sequence label of this book inside `series_name`, if it belongs to that series and has one.
    pub fn series_sequence_for(&self, series_name: &str) -> Option<String> {
        let want = fold_text(series_name);
        self.series_entries_resolved()
            .into_iter()
            .find(|entry| fold_text(&entry.name) == want)
            .and_then(|entry| entry.sequence)
    }

    /// Trimmed, deduplicated genres for this book.
    pub fn genre_entries(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for genre in &self.genres {
            let trimmed = genre.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(fold_text(trimmed)) {
                out.push(trimmed.to_owned());
            }
        }
        out
    }

    /// Every searchable text of the book, folded: credits, series, genres, the description
    /// and the chapter titles.
    pub fn search_fields(&self) -> impl Iterator<Item = &str> {
        [
            self.title.as_str(),
            self.author.as_str(),
            self.narrator.as_str(),
            self.series.as_str(),
            self.year.as_str(),
            self.description.as_str(),
        ]
        .into_iter()
        .chain(self.authors.iter().map(|c| c.name.as_str()))
        .chain(self.narrators.iter().map(|c| c.name.as_str()))
        .chain(self.series_entries.iter().map(|s| s.name.as_str()))
        .chain(self.genres.iter().map(String::as_str))
        .chain(self.chapters.iter().map(|chapter| chapter.title.as_str()))
    }
}

/// The library facets that narrow the list beyond the progress and source filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacetKind {
    Contributor,
    Series,
    Genre,
    Language,
    Decade,
}

impl FacetKind {
    pub const ALL: [Self; 5] = [
        Self::Contributor,
        Self::Series,
        Self::Genre,
        Self::Language,
        Self::Decade,
    ];

    fn slot(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Contributor => "contributor",
            Self::Series => "series",
            Self::Genre => "genre",
            Self::Language => "language",
            Self::Decade => "decade",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Contributor => crate::t!("facet.contributor"),
            Self::Series => crate::t!("facet.series"),
            Self::Genre => crate::t!("facet.genre"),
            Self::Language => crate::t!("facet.language"),
            Self::Decade => crate::t!("facet.decade"),
        }
    }

    /// How a stored facet value reads to people.
    pub fn display(self, value: &str) -> String {
        match self {
            Self::Language => value.to_uppercase(),
            Self::Decade => format!("{value}s"),
            _ => value.to_owned(),
        }
    }

    /// The values this book has for the facet.
    pub fn values(self, book: &Book) -> Vec<String> {
        let mut values: Vec<String> = match self {
            Self::Contributor => book
                .author_entries()
                .into_iter()
                .chain(book.narrator_entries())
                .map(|c| c.name)
                .collect(),
            Self::Series => book
                .series_entries_resolved()
                .into_iter()
                .map(|s| s.name)
                .collect(),
            Self::Genre => book.genre_entries(),
            Self::Language => Some(language(&book.language))
                .filter(|code| !code.is_empty())
                .into_iter()
                .collect(),
            Self::Decade => book
                .release_year()
                .map(|year| (year / 10 * 10).to_string())
                .into_iter()
                .collect(),
        };
        let mut seen = std::collections::HashSet::new();
        values.retain(|value| seen.insert(fold_text(value)));
        values
    }
}

/// The facet values chosen in the filter sheet, and the downloaded state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facets {
    selected: [Option<String>; 5],
    /// `Some(true)` keeps downloaded titles, `Some(false)` titles that are not downloaded.
    pub downloaded: Option<bool>,
}

impl Facets {
    pub fn get(&self, kind: FacetKind) -> Option<&str> {
        self.selected[kind.slot()].as_deref()
    }

    pub fn set(&mut self, kind: FacetKind, value: Option<String>) {
        self.selected[kind.slot()] = value;
    }

    pub fn count(&self) -> usize {
        self.selected.iter().flatten().count() + usize::from(self.downloaded.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether the book has the chosen value of every facet except `skip`; `downloaded` tells
    /// whether the book is on this device and is only asked when that filter is set.
    pub fn includes_except(
        &self,
        book: &Book,
        downloaded: impl FnOnce() -> bool,
        skip: Option<FacetKind>,
    ) -> bool {
        if self.downloaded.is_some_and(|want| want != downloaded()) {
            return false;
        }
        FacetKind::ALL.into_iter().all(|kind| {
            if Some(kind) == skip {
                return true;
            }
            self.get(kind).is_none_or(|want| {
                let want = fold_text(want);
                kind.values(book)
                    .iter()
                    .any(|value| fold_text(value) == want)
            })
        })
    }
}
