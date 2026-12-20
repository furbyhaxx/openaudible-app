//! Text folding for search, the release year of a book and the facets of the library filter.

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
            Self::Contributor => people(&book.author)
                .chain(people(&book.narrator))
                .map(str::to_owned)
                .collect(),
            Self::Series => book.series_base().map(str::to_owned).into_iter().collect(),
            Self::Genre => book
                .genres
                .iter()
                .map(|genre| genre.trim())
                .filter(|genre| !genre.is_empty())
                .map(str::to_owned)
                .collect(),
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
