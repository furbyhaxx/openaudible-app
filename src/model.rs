use serde::{Deserialize, Serialize};

use crate::sources::SourceKind;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Book {
    pub id: String,
    pub source_id: String,
    pub source_name: String,
    pub source_kind: SourceKind,
    pub remote_id: Option<String>,
    #[serde(default)]
    pub episode_id: Option<String>,
    pub title: String,
    pub author: String,
    pub narrator: String,
    #[serde(default)]
    pub authors: Vec<Contributor>,
    #[serde(default)]
    pub narrators: Vec<Contributor>,
    pub description: String,
    pub series: String,
    #[serde(default)]
    pub series_entries: Vec<SeriesEntry>,
    pub genres: Vec<String>,
    pub year: String,
    /// Book language from explicit metadata, or empty when unknown.
    pub language: String,
    /// Server item with text but no playable audio tracks.
    #[serde(default)]
    pub ebook_only: bool,
    pub duration: f64,
    pub has_cover: bool,
    pub chapter_count: usize,
    pub chapters: Vec<Chapter>,
    pub position: f64,
    pub finished: bool,
    pub added_at: u64,
    /// When the book was last listened to, in milliseconds since the Unix epoch; 0 when never.
    #[serde(default)]
    pub last_listened_at: u64,
    /// Normalized ebook format when the item has an attached or standalone ebook (`"epub"`, `"pdf"`, `"cbz"`, `"cbr"`, etc.).
    #[serde(default)]
    pub ebook_format: Option<String>,
    /// Metadata and server inode / filename for an attached or standalone ebook.
    #[serde(default)]
    pub ebook_file: Option<EbookFile>,
    /// Saved reader position (`epubcfi(...)` for EPUB, 1-based page `"1"` for PDF/CBZ/CBR).
    #[serde(default)]
    pub ebook_location: Option<String>,
    /// Normalized reading progress `0.0..=1.0`.
    #[serde(default)]
    pub ebook_progress: f64,
    /// When the book was last read, in milliseconds since the Unix epoch; 0 when never.
    #[serde(default)]
    pub last_read_at: u64,
}

/// File metadata for an attached companion ebook or standalone ebook item.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EbookFile {
    #[serde(default)]
    pub ino: Option<String>,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: u64,
}

/// Time left at which a book counts as heard: closing songs, credits and publisher jingles.
/// 5% of the length, at most three minutes.
pub fn finish_margin(duration: f64) -> f64 {
    (duration * 0.05).min(180.0)
}

/// Whether `position` is close enough to the end for the book to count as finished.
pub fn reached_end(position: f64, duration: f64) -> bool {
    duration > 0.0 && position >= duration - finish_margin(duration)
}

impl Book {
    pub fn is_episode(&self) -> bool {
        self.episode_id.is_some()
    }

    pub fn has_audio(&self) -> bool {
        !self.ebook_only
    }

    pub fn has_ebook(&self) -> bool {
        self.ebook_file.is_some() || self.ebook_format.is_some()
    }

    pub fn ebook_format_parsed(&self) -> Option<crate::reader::EbookFormat> {
        if let Some(fmt) = self.ebook_format.as_deref()
            && let Some(parsed) = crate::reader::EbookFormat::parse(fmt)
        {
            return Some(parsed);
        }
        if let Some(file) = self.ebook_file.as_ref() {
            if let Some(parsed) = crate::reader::EbookFormat::parse(&file.format) {
                return Some(parsed);
            }
            if let Some((_, ext)) = file.filename.rsplit_once('.')
                && let Some(parsed) = crate::reader::EbookFormat::parse(ext)
            {
                return Some(parsed);
            }
        }
        None
    }

    pub fn has_readable_ebook(&self) -> bool {
        self.ebook_format_parsed()
            .is_some_and(|fmt| fmt.is_supported())
    }

    pub fn last_activity_at(&self) -> u64 {
        self.last_listened_at.max(self.last_read_at)
    }

    pub fn reading_in_progress(&self) -> bool {
        (self.ebook_progress > 0.0 || self.ebook_location.is_some()) && !self.finished
    }

    pub fn in_progress(&self) -> bool {
        if self.ebook_only {
            self.reading_in_progress()
        } else {
            (self.position > 0.0 || self.ebook_progress > 0.0) && !self.finished
        }
    }

    pub fn unplayed(&self) -> bool {
        if self.ebook_only {
            self.ebook_progress <= 0.0 && self.ebook_location.is_none() && !self.finished
        } else {
            self.position <= 0.0 && self.ebook_progress <= 0.0 && !self.finished
        }
    }

    pub fn progress(&self) -> f64 {
        if self.finished {
            1.0
        } else if self.ebook_only {
            self.ebook_progress.clamp(0.0, 1.0)
        } else if self.duration > 0.0 && self.position > 0.0 {
            (self.position / self.duration).clamp(0.0, 1.0)
        } else if self.ebook_progress > 0.0 {
            self.ebook_progress.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn chapter_at(&self, position: f64) -> Option<usize> {
        self.chapters
            .iter()
            .rposition(|chapter| position >= chapter.start)
    }

    pub fn series_base(&self) -> Option<&str> {
        if let Some(first) = self
            .series_entries
            .iter()
            .find(|s| !s.name.trim().is_empty())
        {
            return Some(first.name.trim());
        }
        let trimmed = self.series.trim();
        if trimmed.is_empty() {
            return None;
        }
        let first = trimmed.split(',').next().unwrap_or(trimmed).trim();
        let base = first.split(" #").next().unwrap_or(first).trim();
        (!base.is_empty()).then_some(base)
    }

    pub fn matches(&self, query: &str) -> bool {
        SearchQuery::new(query).matches(self)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Chapter {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    #[serde(default)]
    pub id: String,
    pub library_item_id: String,
    pub time: f64,
    pub title: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CustomList {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub book_ids: Vec<String>,
}

pub use crate::stats::{CalendarDate, DayStats, ListeningSession, ListeningStats, SessionCursor};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFolder {
    pub id: String,
    #[serde(default)]
    pub full_path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub id: String,
    pub name: String,
    pub media_type: String,
    #[serde(default)]
    pub folders: Vec<LibraryFolder>,
}

/// Server permissions retained with the source for offline decisions.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct UserContext {
    pub download: bool,
    pub guest: bool,
}
impl UserContext {
    pub fn can_download(&self) -> bool {
        self.download
    }
    pub fn can_sync_progress(&self) -> bool {
        !self.guest
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AuthSession {
    pub server: String,
    pub username: String,
    pub(crate) token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refresh_token: Option<String>,
    #[serde(default)]
    pub is_admin: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BookFilter {
    #[default]
    All,
    Unplayed,
    InProgress,
    Finished,
}

impl BookFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Unplayed, Self::InProgress, Self::Finished];
    pub const PILLS: [Self; 3] = [Self::Unplayed, Self::InProgress, Self::Finished];

    pub fn key(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unplayed => "Unplayed",
            Self::InProgress => "In Progress",
            Self::Finished => "Finished",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => crate::t!("filter.all"),
            Self::Unplayed => crate::t!("filter.unplayed"),
            Self::InProgress => crate::t!("filter.in_progress"),
            Self::Finished => crate::t!("filter.finished"),
        }
    }

    pub fn includes(self, book: &Book) -> bool {
        match self {
            Self::All => true,
            Self::Unplayed => book.unplayed(),
            Self::InProgress => book.in_progress(),
            Self::Finished => book.finished,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum SortBy {
    /// Last listened first; titles never listened to follow, started ones before the rest.
    #[default]
    RecentActivity,
    /// Listened longest ago first, to find abandoned titles.
    LeastRecentActivity,
    RecentlyAdded,
    ReleaseNewest,
    ReleaseOldest,
    DurationShort,
    DurationLong,
    ProgressMost,
    ProgressLeast,
    TitleAsc,
    TitleDesc,
    AuthorAsc,
    AuthorDesc,
    Narrator,
    NarratorDesc,
}

impl SortBy {
    pub const ALL: [Self; 15] = [
        Self::RecentActivity,
        Self::LeastRecentActivity,
        Self::RecentlyAdded,
        Self::ReleaseNewest,
        Self::ReleaseOldest,
        Self::DurationShort,
        Self::DurationLong,
        Self::ProgressMost,
        Self::ProgressLeast,
        Self::TitleAsc,
        Self::TitleDesc,
        Self::AuthorAsc,
        Self::AuthorDesc,
        Self::Narrator,
        Self::NarratorDesc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RecentActivity => crate::t!("sort.recent_activity"),
            Self::LeastRecentActivity => crate::t!("sort.least_recent_activity"),
            Self::RecentlyAdded => crate::t!("sort.recently_added"),
            Self::ReleaseNewest => crate::t!("sort.release_newest"),
            Self::ReleaseOldest => crate::t!("sort.release_oldest"),
            Self::DurationShort => crate::t!("sort.duration_short"),
            Self::DurationLong => crate::t!("sort.duration_long"),
            Self::ProgressMost => crate::t!("sort.progress_most"),
            Self::ProgressLeast => crate::t!("sort.progress_least"),
            Self::TitleAsc => crate::t!("sort.title_asc"),
            Self::TitleDesc => crate::t!("sort.title_desc"),
            Self::AuthorAsc => crate::t!("sort.author_asc"),
            Self::AuthorDesc => crate::t!("sort.author_desc"),
            Self::Narrator => crate::t!("sort.narrator_asc"),
            Self::NarratorDesc => crate::t!("sort.narrator_desc"),
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::RecentActivity => crate::t!("sort.short.recent_activity"),
            Self::LeastRecentActivity => crate::t!("sort.short.least_recent_activity"),
            Self::RecentlyAdded => crate::t!("sort.short.recently_added"),
            Self::ReleaseNewest => crate::t!("sort.short.release_newest"),
            Self::ReleaseOldest => crate::t!("sort.short.release_oldest"),
            Self::DurationShort => crate::t!("sort.short.duration_short"),
            Self::DurationLong => crate::t!("sort.short.duration_long"),
            Self::ProgressMost => crate::t!("sort.short.progress_most"),
            Self::ProgressLeast => crate::t!("sort.short.progress_least"),
            Self::TitleAsc => crate::t!("sort.short.title_asc"),
            Self::TitleDesc => crate::t!("sort.short.title_desc"),
            Self::AuthorAsc => crate::t!("sort.short.author_asc"),
            Self::AuthorDesc => crate::t!("sort.short.author_desc"),
            Self::Narrator => crate::t!("sort.short.narrator_asc"),
            Self::NarratorDesc => crate::t!("sort.short.narrator_desc"),
        }
    }

    /// Orders `indices` into `books`. Missing values (no release year, never listened to) sort
    /// last in both directions; ties fall back to the title, then to the position in `books`.
    pub fn sort_indices(self, books: &[Book], indices: &mut [usize]) {
        use std::cmp::Ordering;
        /// `Some` values before `None`, ordered by `order`.
        fn present_first<T>(
            a: Option<T>,
            b: Option<T>,
            order: impl Fn(T, T) -> Ordering,
        ) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) => order(a, b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
        fn listened(book: &Book) -> Option<u64> {
            let at = book.last_activity_at();
            (at > 0).then_some(at)
        }
        let text: Option<(fn(&Book) -> &str, bool)> = match self {
            Self::TitleAsc => Some((|b| &b.title, false)),
            Self::TitleDesc => Some((|b| &b.title, true)),
            Self::AuthorAsc => Some((|b| &b.author, false)),
            Self::AuthorDesc => Some((|b| &b.author, true)),
            Self::Narrator => Some((|b| &b.narrator, false)),
            Self::NarratorDesc => Some((|b| &b.narrator, true)),
            _ => None,
        };
        if let Some((field, descending)) = text {
            let mut keyed: Vec<(String, String, usize)> = indices
                .iter()
                .map(|&i| (fold_text(field(&books[i])), fold_text(&books[i].title), i))
                .collect();
            keyed.sort_by(|a, b| {
                let primary = if descending {
                    b.0.cmp(&a.0)
                } else {
                    a.0.cmp(&b.0)
                };
                primary
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            for (slot, (_, _, i)) in indices.iter_mut().zip(keyed) {
                *slot = i;
            }
            return;
        }
        indices.sort_by(|&a, &b| {
            let (ba, bb) = (&books[a], &books[b]);
            let ord = match self {
                Self::RecentActivity => present_first(listened(ba), listened(bb), |x, y| y.cmp(&x))
                    .then_with(|| bb.in_progress().cmp(&ba.in_progress()))
                    .then_with(|| bb.added_at.cmp(&ba.added_at)),
                Self::LeastRecentActivity => {
                    present_first(listened(ba), listened(bb), |x, y| x.cmp(&y))
                        .then_with(|| bb.in_progress().cmp(&ba.in_progress()))
                        .then_with(|| ba.added_at.cmp(&bb.added_at))
                }
                Self::RecentlyAdded => bb.added_at.cmp(&ba.added_at),
                Self::ReleaseNewest => {
                    present_first(ba.release_year(), bb.release_year(), |x, y| y.cmp(&x))
                }
                Self::ReleaseOldest => {
                    present_first(ba.release_year(), bb.release_year(), |x, y| x.cmp(&y))
                }
                Self::DurationShort => ba.duration.total_cmp(&bb.duration),
                Self::DurationLong => bb.duration.total_cmp(&ba.duration),
                Self::ProgressMost => bb.progress().total_cmp(&ba.progress()),
                Self::ProgressLeast => ba.progress().total_cmp(&bb.progress()),
                _ => Ordering::Equal,
            };
            ord.then_with(|| fold_text(&ba.title).cmp(&fold_text(&bb.title)))
                .then_with(|| a.cmp(&b))
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibrarySubTab {
    #[default]
    Listen,
    Audiobooks,
    Podcasts,
    Lists,
}

impl LibrarySubTab {
    pub const ALL: [Self; 4] = [Self::Listen, Self::Audiobooks, Self::Podcasts, Self::Lists];

    pub fn key(self) -> &'static str {
        match self {
            Self::Listen => "Listen",
            Self::Audiobooks => "Audiobooks",
            Self::Podcasts => "Podcasts",
            Self::Lists => "Lists",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Listen => crate::t!("subtab.listen"),
            Self::Audiobooks => crate::t!("subtab.audiobooks"),
            Self::Podcasts => crate::t!("subtab.podcasts"),
            Self::Lists => crate::t!("subtab.lists"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SleepTimer {
    #[default]
    Off,
    Minutes(u32),
    /// Stop at the end of `count` chapters from the current chapter (`1` = end of current chapter).
    EndOfChapters(u32),
    /// Stop at the end of the audiobook.
    EndOfBook,
}

impl SleepTimer {
    /// Convenience alias for end of the current chapter (`EndOfChapters(1)`).
    pub const END_OF_CHAPTER: Self = Self::EndOfChapters(1);

    pub fn key(self) -> String {
        match self {
            Self::Off => "Off".into(),
            Self::Minutes(minutes) => format!("{minutes} min"),
            Self::EndOfChapters(1) => "End of chapter".into(),
            Self::EndOfChapters(n) => format!("End of {n} chapters"),
            Self::EndOfBook => "End of book".into(),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Off => crate::t!("player.sleep_off").into(),
            Self::Minutes(minutes) => format_timer_minutes(minutes),
            Self::EndOfChapters(1) => crate::t!("player.sleep_chapter").into(),
            Self::EndOfChapters(n) => crate::tf!("player.sleep_chapters", "count" => n),
            Self::EndOfBook => crate::t!("player.sleep_book").into(),
        }
    }

    pub fn short_label(self) -> String {
        match self {
            Self::Off => crate::t!("player.timer").into(),
            Self::Minutes(minutes) => format_timer_short(minutes),
            Self::EndOfChapters(1) => crate::t!("player.sleep_chip_chapter").into(),
            Self::EndOfChapters(n) => crate::tf!("player.sleep_chip_chapters", "count" => n),
            Self::EndOfBook => crate::t!("player.sleep_chip_book").into(),
        }
    }
}

pub fn format_timer_minutes(minutes: u32) -> String {
    let h = minutes / 60;
    let m = minutes % 60;
    match (h, m) {
        (0, m) => crate::tf!("player.sleep_minutes", "minutes" => m),
        (h, 0) => crate::tf!("player.sleep_hours", "hours" => h),
        (h, m) => crate::tf!("player.sleep_hours_minutes", "hours" => h, "minutes" => m),
    }
}

pub fn format_timer_short(minutes: u32) -> String {
    let h = minutes / 60;
    let m = minutes % 60;
    match (h, m) {
        (0, m) => crate::tf!("time.short_m","m"=>m),
        (h, 0) => crate::tf!("time.short_h","h"=>h),
        (h, m) => crate::tf!("time.short_hm","h"=>h,"m"=>format_args!("{m:02}")),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppTab {
    #[default]
    Home,
    Library,
    Search,
    Settings,
}

impl AppTab {
    pub const ALL: [Self; 4] = [Self::Home, Self::Library, Self::Search, Self::Settings];

    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Library => "Library",
            Self::Search => "Search",
            Self::Settings => "Profile",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => crate::t!("tab.home"),
            Self::Library => crate::t!("tab.library"),
            Self::Search => crate::t!("tab.search"),
            Self::Settings => crate::t!("tab.profile"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Root,
    BookDetail(String),
    Reader(String),
    PodcastShow(String, String),
    Series,
    Authors,
    Narrators,
    Genres,
    Collection(CollectionKind),
    RemoteList { source_id: String, list_id: String },
    ServerAdmin(String),
}

/// A list that can be shown as rows or as cards. The choice is remembered per surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListSurface {
    Books,
    Series,
    Authors,
    Narrators,
    Genres,
    Collection,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionKind {
    Favorites,
    Queue,
    RecentlyAdded,
    InProgress,
    Series(String),
    Author(String),
    Narrator(String),
    Genre(String),
    CustomList(String),
}

impl CollectionKind {
    /// Whether the user can remove members from this collection's page.
    pub fn is_editable(&self) -> bool {
        matches!(self, Self::Favorites | Self::Queue | Self::CustomList(_))
    }
}

pub fn fmt_hms(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

pub fn fmt_remaining(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).ceil() as u64;
    match (minutes / 60, minutes % 60) {
        (0, m) => crate::tf!("time.remaining_m", "m" => m),
        (h, 0) => crate::tf!("time.remaining_h", "h" => h),
        (h, m) => crate::tf!("time.remaining_hm", "h" => h, "m" => m),
    }
}

/// A storage size for people: "0 MB", "340 MB", "1.2 GB".
pub fn fmt_bytes(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    let mb = bytes as f64 / MB;
    if mb >= 1000.0 {
        format!("{:.1}\u{00A0}GB", mb / 1000.0)
    } else {
        format!("{mb:.0}\u{00A0}MB")
    }
}

pub fn fmt_duration_short(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0).round() as u64;
    match (minutes / 60, minutes % 60) {
        (0, m) => crate::tf!("time.short_m", "m" => m),
        (h, 0) => crate::tf!("time.short_h", "h" => h),
        (h, m) => crate::tf!("time.short_hm", "h" => h, "m" => m),
    }
}

#[path = "demo.rs"]
mod demo;
pub use demo::demo_books;

#[path = "model_facets.rs"]
mod facets;
pub use facets::{
    Contributor, FacetKind, Facets, SeriesEntry, compare_series_books, fold_text, now_ms,
    parse_series_string, people,
};

/// A search text split into folded words; a book matches when every word occurs in one of
/// its searchable fields.
pub struct SearchQuery(Vec<String>);

impl SearchQuery {
    pub fn new(query: &str) -> Self {
        Self(
            fold_text(query)
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn matches(&self, book: &Book) -> bool {
        let mut haystack = String::new();
        for field in book.search_fields() {
            haystack.push_str(&fold_text(field));
            haystack.push('\n');
        }
        self.0.iter().all(|word| haystack.contains(word.as_str()))
    }
}

/// Groups candidate twins: the title folded to lowercase words.
pub fn merge_key(title: &str) -> String {
    words(title).join(" ")
}

/// Whether two books from different sources are the same recording: the same title and
/// length, a shared author and the same language. An unknown author or language on either
/// side does not keep them apart; the title and length still have to match.
pub fn same_book(a: &Book, b: &Book) -> bool {
    if a.episode_id.is_some() || b.episode_id.is_some() {
        return false;
    }
    let close = (a.duration - b.duration).abs() <= (a.duration.max(b.duration) * 0.005).max(2.0);
    a.duration > 0.0
        && b.duration > 0.0
        && close
        && merge_key(&a.title) == merge_key(&b.title)
        && compatible(&authors(&a.author), &authors(&b.author), |x, y| {
            x.iter().any(|n| y.contains(n))
        })
        && compatible(&language(&a.language), &language(&b.language), |x, y| {
            x == y
        })
}

fn compatible<T: Default + PartialEq>(a: &T, b: &T, same: impl Fn(&T, &T) -> bool) -> bool {
    let unknown = T::default();
    *a == unknown || *b == unknown || same(a, b)
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('ß', "ss")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn authors(text: &str) -> Vec<String> {
    let text = text.replace(" und ", ",").replace(" and ", ",");
    text.split([',', '&', ';', '/'])
        .map(|name| words(name).join(" "))
        .filter(|name| !name.is_empty())
        .collect()
}

/// The ISO 639-1 code for a language tag or name, lowercase; empty when unknown.
fn language(text: &str) -> String {
    let primary = text
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    match primary.as_str() {
        "" | "und" | "unknown" => String::new(),
        "ger" | "deu" | "german" | "deutsch" => "de".into(),
        "eng" | "english" | "englisch" => "en".into(),
        "fre" | "fra" | "french" | "französisch" => "fr".into(),
        "spa" | "spanish" | "spanisch" => "es".into(),
        "ita" | "italian" | "italienisch" => "it".into(),
        "dut" | "nld" | "dutch" | "niederländisch" => "nl".into(),
        _ => primary,
    }
}

#[cfg(test)]
mod merge_tests {
    use super::{Book, finish_margin, reached_end, same_book};

    fn book(title: &str, author: &str, duration: f64, language: &str) -> Book {
        let mut book = super::demo_books().remove(0);
        book.title = title.into();
        book.author = author.into();
        book.duration = duration;
        book.language = language.into();
        book
    }

    #[test]
    fn same_recording_from_two_sources_matches() {
        let local = book("Das Klugscheißerchen", "Marc-Uwe Kling", 1741.93, "");
        let server = book("das klugscheisserchen", "Marc-Uwe Kling", 1741.93, "");
        assert!(same_book(&local, &server));
        let co_author = book(
            "Das NEINhorn",
            "Boris Löbsack, Marc-Uwe Kling",
            2532.84,
            "de",
        );
        assert!(same_book(
            &book("Das NEINhorn", "Marc-Uwe Kling", 2533.9, "German"),
            &co_author
        ));
    }

    #[test]
    fn different_length_author_or_language_keeps_books_apart() {
        let base = book("Der Ostermann", "Marc-Uwe Kling", 837.2, "de");
        for other in [
            book("Der Ostermann", "Marc-Uwe Kling", 900.0, "de"),
            book("Der Ostermann", "Someone Else", 837.2, "de"),
            book("Der Ostermann", "Marc-Uwe Kling", 837.2, "en-US"),
            book("Der Osterhase", "Marc-Uwe Kling", 837.2, "de"),
            book("Der Ostermann", "Marc-Uwe Kling", 0.0, "de"),
        ] {
            assert!(
                !same_book(&base, &other),
                "{} {} {}",
                other.title,
                other.author,
                other.duration
            );
        }
    }

    #[test]
    fn closing_credits_count_as_heard() {
        let episode = 2260.78;
        assert!((finish_margin(episode) - 113.04).abs() < 0.01);
        assert!(reached_end(episode - 100.0, episode));
        assert!(!reached_end(episode - 130.0, episode));
        let novel = 20.0 * 3600.0;
        assert_eq!(finish_margin(novel), 180.0);
        assert!(!reached_end(novel - 600.0, novel));
        assert!(!reached_end(0.0, 10.0));
        assert!(!reached_end(0.0, 0.0));
    }
}

#[cfg(test)]
mod browse_tests {
    use super::{Book, FacetKind, Facets, SearchQuery, SortBy, demo_books};

    fn book(id: &str, title: &str) -> Book {
        let mut book = demo_books().remove(0);
        book.id = id.into();
        book.title = title.into();
        book.author = String::new();
        book.narrator = String::new();
        book.series = String::new();
        book.genres.clear();
        book.description = String::new();
        book.chapters.clear();
        book.year = String::new();
        book.position = 0.0;
        book.finished = false;
        book.added_at = 0;
        book.last_listened_at = 0;
        book
    }

    fn order(sort: SortBy, books: &[Book]) -> Vec<&str> {
        let mut indices: Vec<usize> = (0..books.len()).collect();
        sort.sort_indices(books, &mut indices);
        indices.into_iter().map(|i| books[i].id.as_str()).collect()
    }

    #[test]
    fn recent_activity_ranks_by_last_listened_not_by_addition() {
        let mut old_played = book("old-played", "Old");
        old_played.position = 100.0;
        old_played.added_at = 1;
        old_played.last_listened_at = 9_000;
        let mut newer_played = book("newer-played", "Newer");
        newer_played.position = 100.0;
        newer_played.added_at = 2;
        newer_played.last_listened_at = 5_000;
        let mut untouched = book("untouched", "Fresh");
        untouched.added_at = 99;
        let mut started_without_time = book("no-time", "Legacy");
        started_without_time.position = 50.0;
        started_without_time.added_at = 3;
        let books = [untouched, newer_played, started_without_time, old_played];
        assert_eq!(
            order(SortBy::RecentActivity, &books),
            ["old-played", "newer-played", "no-time", "untouched"]
        );
        assert_eq!(
            order(SortBy::LeastRecentActivity, &books),
            ["newer-played", "old-played", "no-time", "untouched"]
        );
        assert_eq!(
            order(SortBy::RecentlyAdded, &books),
            ["untouched", "no-time", "newer-played", "old-played"]
        );
    }

    #[test]
    fn a_missing_release_year_sorts_last_in_both_directions() {
        let mut a = book("a", "Alpha");
        a.year = "2001".into();
        let mut b = book("b", "Beta");
        b.year = "1998".into();
        let missing = book("missing", "Aardvark");
        let mut malformed = book("malformed", "Bravo");
        malformed.year = "n/a".into();
        let mut tie = book("tie", "Zulu");
        tie.year = "2001".into();
        let books = [missing, a, malformed, b, tie];
        assert_eq!(
            order(SortBy::ReleaseNewest, &books),
            ["a", "tie", "b", "missing", "malformed"]
        );
        assert_eq!(
            order(SortBy::ReleaseOldest, &books),
            ["b", "a", "tie", "missing", "malformed"]
        );
    }

    #[test]
    fn progress_and_narrator_sort_in_both_directions() {
        let mut half = book("half", "Half");
        half.duration = 1000.0;
        half.position = 500.0;
        let mut finished = book("done", "Done");
        finished.finished = true;
        let fresh = book("fresh", "Fresh");
        let books = [half, finished, fresh];
        assert_eq!(
            order(SortBy::ProgressMost, &books),
            ["done", "half", "fresh"]
        );
        assert_eq!(
            order(SortBy::ProgressLeast, &books),
            ["fresh", "half", "done"]
        );

        let mut a = book("a", "A");
        a.narrator = "Émile Zola".into();
        let mut b = book("b", "B");
        b.narrator = "Alain Zed".into();
        let books = [a, b];
        assert_eq!(order(SortBy::Narrator, &books), ["b", "a"]);
        assert_eq!(order(SortBy::NarratorDesc, &books), ["a", "b"]);
    }

    #[test]
    fn search_finds_descriptions_chapters_and_accented_names() {
        let mut novel = book("novel", "Quiet Harbour");
        novel.description = "A heron watches the mudflats".into();
        novel.author = "Éric Müller".into();
        novel.chapters = vec![super::Chapter {
            id: 0,
            start: 0.0,
            end: 10.0,
            title: "The Tidewater Gate".into(),
        }];
        for (query, expected) in [
            ("heron", true),
            ("eric muller", true),
            ("ÉRIC", true),
            ("tidewater", true),
            ("heron gate", true),
            ("heron lighthouse", false),
        ] {
            assert_eq!(SearchQuery::new(query).matches(&novel), expected, "{query}");
        }
    }

    #[test]
    fn facets_narrow_by_contributor_decade_and_language() {
        let mut a = book("a", "A");
        a.author = "Mara Vale, Nina Moss".into();
        a.narrator = "Eleanor Hart".into();
        a.year = "1994".into();
        a.language = "German".into();
        let mut b = book("b", "B");
        b.author = "Nina Moss".into();
        b.year = "2003".into();
        b.language = "en".into();
        assert_eq!(FacetKind::Decade.values(&a), ["1990"]);
        assert_eq!(FacetKind::Language.values(&a), ["de"]);

        let mut facets = Facets::default();
        facets.set(FacetKind::Contributor, Some("nina moss".into()));
        assert!(facets.includes_except(&a, || false, None));
        assert!(facets.includes_except(&b, || false, None));
        facets.set(FacetKind::Decade, Some("2000".into()));
        assert!(!facets.includes_except(&a, || false, None));
        assert!(facets.includes_except(&b, || false, None));
        assert!(facets.includes_except(&a, || false, Some(FacetKind::Decade)));
        facets.downloaded = Some(true);
        assert!(!facets.includes_except(&b, || false, None));
        assert!(facets.includes_except(&b, || true, None));
        assert_eq!(facets.count(), 3);
        facets.clear();
        assert!(facets.is_empty());
    }
}
