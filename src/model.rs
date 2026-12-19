use serde::{Deserialize, Serialize};

use crate::sources::SourceKind;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Book {
    pub id: String,
    pub source_id: String,
    pub source_name: String,
    pub source_kind: SourceKind,
    pub remote_id: Option<String>,
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub description: String,
    pub series: String,
    pub genres: Vec<String>,
    pub year: String,
    /// Book language from explicit metadata, or empty when unknown.
    pub language: String,
    pub duration: f64,
    pub has_cover: bool,
    pub chapter_count: usize,
    pub chapters: Vec<Chapter>,
    pub position: f64,
    pub finished: bool,
    pub added_at: u64,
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
    pub fn in_progress(&self) -> bool {
        self.position > 0.0 && !self.finished
    }

    pub fn unplayed(&self) -> bool {
        self.position <= 0.0 && !self.finished
    }

    pub fn progress(&self) -> f64 {
        if self.finished {
            1.0
        } else if self.duration > 0.0 {
            (self.position / self.duration).clamp(0.0, 1.0)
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
        let trimmed = self.series.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(trimmed.split(" #").next().unwrap_or(trimmed).trim())
    }

    pub fn matches(&self, query: &str) -> bool {
        let mut fields = vec![
            self.title.to_lowercase(),
            self.author.to_lowercase(),
            self.narrator.to_lowercase(),
            self.series.to_lowercase(),
        ];
        fields.extend(self.genres.iter().map(|g| g.to_lowercase()));
        query.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            fields.iter().any(|field| field.contains(&word))
        })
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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ListeningStats {
    pub total_minutes: u64,
    pub streak_days: u32,
    pub sessions: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub id: String,
    pub name: String,
    pub media_type: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AuthSession {
    pub server: String,
    pub username: String,
    pub(crate) token: String,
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
    #[default]
    RecentActivity,
    ReleaseNewest,
    ReleaseOldest,
    DurationShort,
    DurationLong,
    TitleAsc,
    TitleDesc,
    AuthorAsc,
    AuthorDesc,
    Narrator,
}

impl SortBy {
    pub const ALL: [Self; 10] = [
        Self::RecentActivity,
        Self::ReleaseNewest,
        Self::ReleaseOldest,
        Self::DurationShort,
        Self::DurationLong,
        Self::TitleAsc,
        Self::TitleDesc,
        Self::AuthorAsc,
        Self::AuthorDesc,
        Self::Narrator,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RecentActivity => crate::t!("sort.recent_activity"),
            Self::ReleaseNewest => crate::t!("sort.release_newest"),
            Self::ReleaseOldest => crate::t!("sort.release_oldest"),
            Self::DurationShort => crate::t!("sort.duration_short"),
            Self::DurationLong => crate::t!("sort.duration_long"),
            Self::TitleAsc => crate::t!("sort.title_asc"),
            Self::TitleDesc => crate::t!("sort.title_desc"),
            Self::AuthorAsc => crate::t!("sort.author_asc"),
            Self::AuthorDesc => crate::t!("sort.author_desc"),
            Self::Narrator => crate::t!("sort.narrator"),
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::RecentActivity => crate::t!("sort.short.recent_activity"),
            Self::ReleaseNewest => crate::t!("sort.short.release_newest"),
            Self::ReleaseOldest => crate::t!("sort.short.release_oldest"),
            Self::DurationShort => crate::t!("sort.short.duration_short"),
            Self::DurationLong => crate::t!("sort.short.duration_long"),
            Self::TitleAsc => crate::t!("sort.short.title_asc"),
            Self::TitleDesc => crate::t!("sort.short.title_desc"),
            Self::AuthorAsc => crate::t!("sort.short.author_asc"),
            Self::AuthorDesc => crate::t!("sort.short.author_desc"),
            Self::Narrator => crate::t!("sort.short.narrator"),
        }
    }

    pub fn sort_indices(self, books: &[Book], indices: &mut [usize]) {
        fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
            a.bytes()
                .map(|c| c.to_ascii_lowercase())
                .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
        }
        indices.sort_by(|&a, &b| {
            let (ba, bb) = (&books[a], &books[b]);
            let ord = match self {
                Self::RecentActivity => bb
                    .in_progress()
                    .cmp(&ba.in_progress())
                    .then_with(|| bb.added_at.cmp(&ba.added_at)),
                Self::ReleaseNewest => bb.year.cmp(&ba.year),
                Self::ReleaseOldest => ba.year.cmp(&bb.year),
                Self::DurationShort => ba.duration.total_cmp(&bb.duration),
                Self::DurationLong => bb.duration.total_cmp(&ba.duration),
                Self::TitleAsc => cmp_ascii_ci(&ba.title, &bb.title),
                Self::TitleDesc => cmp_ascii_ci(&bb.title, &ba.title),
                Self::AuthorAsc => cmp_ascii_ci(&ba.author, &bb.author),
                Self::AuthorDesc => cmp_ascii_ci(&bb.author, &ba.author),
                Self::Narrator => cmp_ascii_ci(&ba.narrator, &bb.narrator),
            };
            ord.then_with(|| cmp_ascii_ci(&ba.title, &bb.title))
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibrarySubTab {
    #[default]
    Listen,
    Audiobooks,
    Lists,
}

impl LibrarySubTab {
    pub const ALL: [Self; 3] = [Self::Listen, Self::Audiobooks, Self::Lists];

    pub fn key(self) -> &'static str {
        match self {
            Self::Listen => "Listen",
            Self::Audiobooks => "Audiobooks",
            Self::Lists => "Lists",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Listen => crate::t!("subtab.listen"),
            Self::Audiobooks => crate::t!("subtab.audiobooks"),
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
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}m"),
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
    Series,
    Authors,
    Genres,
    Collection(CollectionKind),
}

/// A list that can be shown as rows or as cards. The choice is remembered per surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListSurface {
    Books,
    Series,
    Authors,
    Genres,
    Collection,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionKind {
    Favorites,
    Queue,
    Finished,
    InProgress,
    Series(String),
    Author(String),
    Narrator(String),
    Genre(String),
    CustomList(String),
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
        format!("{:.1} GB", mb / 1000.0)
    } else {
        format!("{mb:.0} MB")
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

/// Groups candidate twins: the title folded to lowercase words.
pub fn merge_key(title: &str) -> String {
    words(title).join(" ")
}

/// Whether two books from different sources are the same recording: the same title and
/// length, a shared author and the same language. An unknown author or language on either
/// side does not keep them apart; the title and length still have to match.
pub fn same_book(a: &Book, b: &Book) -> bool {
    let close = (a.duration - b.duration).abs() <= (a.duration.max(b.duration) * 0.005).max(2.0);
    a.duration > 0.0
        && b.duration > 0.0
        && close
        && merge_key(&a.title) == merge_key(&b.title)
        && compatible(&authors(&a.author), &authors(&b.author), |x, y| x.iter().any(|n| y.contains(n)))
        && compatible(&language(&a.language), &language(&b.language), |x, y| x == y)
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
    let primary = text.trim().split(['-', '_']).next().unwrap_or_default().to_lowercase();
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
    use super::{finish_margin, reached_end, same_book, Book};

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
        let co_author = book("Das NEINhorn", "Boris Löbsack, Marc-Uwe Kling", 2532.84, "de");
        assert!(same_book(&book("Das NEINhorn", "Marc-Uwe Kling", 2533.9, "German"), &co_author));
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
            assert!(!same_book(&base, &other), "{} {} {}", other.title, other.author, other.duration);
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
