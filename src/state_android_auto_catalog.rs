//! Android Auto media-ID parsing, browse catalog hierarchy, search and queue projection.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;

use crate::model::{Book, Chapter, CustomList, SearchQuery, SortBy, fmt_hms, fold_text};
use crate::sources::SourceKind;

pub const AUTO_ROOT_ID: &str = "oa:root";
pub const AUTO_TAB_CONTINUE: &str = "oa:tab:continue";
pub const AUTO_TAB_LIBRARY: &str = "oa:tab:library";
pub const AUTO_TAB_LISTS: &str = "oa:tab:lists";
pub const AUTO_TAB_RECENT: &str = "oa:tab:recent";
pub const AUTO_QUEUE_ID: &str = "oa:queue";
pub const AUTO_FAVORITES_ID: &str = "oa:favorites";
pub const AUTO_DOWNLOADED_ID: &str = "oa:downloaded";
pub const AUTO_CHAPTERS_ID: &str = "oa:chapters";
pub const AUTO_SERIES_LIST_ID: &str = "oa:series";
pub const AUTO_AUTHORS_LIST_ID: &str = "oa:authors";

const DOWNLOAD_STATUS_NOT_DOWNLOADED: i64 = 0;
const DOWNLOAD_STATUS_DOWNLOADING: i64 = 1;
const DOWNLOAD_STATUS_DOWNLOADED: i64 = 2;

const PLAYBACK_STATUS_NOT_PLAYED: i32 = 0;
const PLAYBACK_STATUS_PARTIAL: i32 = 1;
const PLAYBACK_STATUS_PLAYED: i32 = 2;

const MAX_RECENT_ITEMS: usize = 30;

/// Parsed Android Auto browse/playback identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoMediaId {
    Root,
    TabContinue,
    TabLibrary,
    TabLists,
    TabRecent,
    Queue,
    Favorites,
    Downloaded,
    ActiveChapters,
    SeriesList,
    Series(String),
    AuthorsList,
    Author(String),
    CustomList(String),
    Book(String),
    Chapter { book_id: String, index: usize },
}

impl AutoMediaId {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            AUTO_ROOT_ID => Some(Self::Root),
            AUTO_TAB_CONTINUE => Some(Self::TabContinue),
            AUTO_TAB_LIBRARY => Some(Self::TabLibrary),
            AUTO_TAB_LISTS => Some(Self::TabLists),
            AUTO_TAB_RECENT => Some(Self::TabRecent),
            AUTO_QUEUE_ID => Some(Self::Queue),
            AUTO_FAVORITES_ID => Some(Self::Favorites),
            AUTO_DOWNLOADED_ID => Some(Self::Downloaded),
            AUTO_CHAPTERS_ID => Some(Self::ActiveChapters),
            AUTO_SERIES_LIST_ID => Some(Self::SeriesList),
            AUTO_AUTHORS_LIST_ID => Some(Self::AuthorsList),
            _ => {
                if let Some(name) = raw.strip_prefix("oa:series:") {
                    (!name.is_empty()).then(|| Self::Series(name.to_owned()))
                } else if let Some(name) = raw.strip_prefix("oa:author:") {
                    (!name.is_empty()).then(|| Self::Author(name.to_owned()))
                } else if let Some(id) = raw.strip_prefix("oa:list:") {
                    (!id.is_empty()).then(|| Self::CustomList(id.to_owned()))
                } else if let Some(id) = raw.strip_prefix("oa:book:") {
                    (!id.is_empty()).then(|| Self::Book(id.to_owned()))
                } else if let Some(rest) = raw.strip_prefix("oa:chapter:") {
                    let (idx, book_id) = rest.split_once(':')?;
                    let index = idx.parse().ok()?;
                    (!book_id.is_empty()).then(|| Self::Chapter {
                        book_id: book_id.to_owned(),
                        index,
                    })
                } else {
                    None
                }
            }
        }
    }

    pub fn book_media_id(book_id: &str) -> String {
        format!("oa:book:{book_id}")
    }

    pub fn chapter_media_id(book_id: &str, index: usize) -> String {
        format!("oa:chapter:{index}:{book_id}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutoBrowseItem {
    pub media_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub browsable: bool,
    pub playable: bool,
    pub cover_book_id: Option<String>,
    pub download_status: i64,
    pub playback_status: i32,
    pub completion_pct: Option<f64>,
    pub group_title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AutoQueueEntry {
    pub queue_id: i64,
    pub media_id: String,
    pub title: String,
    pub subtitle: String,
    pub cover_book_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoQueueTarget {
    Book(String),
    Chapter { book_id: String, index: usize },
}

#[derive(Clone, Default)]
pub struct AutoCatalogSnapshot {
    pub books: Arc<Vec<Book>>,
    pub queue_ids: Vec<String>,
    pub favorite_ids: Vec<String>,
    pub custom_lists: Vec<CustomList>,
    pub sort_by: SortBy,
    pub online: bool,
    pub has_sources: bool,
    pub demo_mode: bool,
    pub on_device_ids: HashSet<String>,
    pub downloading_ids: HashSet<String>,
    pub signed_out_sources: HashSet<String>,
    pub active_book: Option<Book>,
    pub detail_chapters: HashMap<String, Vec<Chapter>>,
}

pub fn browse_children_from(
    catalog: &AutoCatalogSnapshot,
    active_book_id: Option<&str>,
    parent_id: &str,
) -> Vec<AutoBrowseItem> {
    let Some(id) = AutoMediaId::parse(parent_id) else {
        return Vec::new();
    };
    match id {
        AutoMediaId::Root => root_tabs(catalog, active_book_id),
        AutoMediaId::TabContinue => continue_items(catalog, active_book_id),
        AutoMediaId::TabLibrary => library_items(catalog),
        AutoMediaId::TabLists => list_folders(catalog, active_book_id),
        AutoMediaId::TabRecent => recent_items(catalog),
        AutoMediaId::Queue => books_by_id_items(catalog, &catalog.queue_ids),
        AutoMediaId::Favorites => books_by_id_items(catalog, &catalog.favorite_ids),
        AutoMediaId::Downloaded => downloaded_items(catalog),
        AutoMediaId::ActiveChapters => active_chapter_items(catalog, active_book_id),
        AutoMediaId::SeriesList => series_folder_items(catalog),
        AutoMediaId::Series(name) => series_book_items(catalog, &name),
        AutoMediaId::AuthorsList => author_folder_items(catalog),
        AutoMediaId::Author(name) => author_book_items(catalog, &name),
        AutoMediaId::CustomList(list_id) => catalog
            .custom_lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| books_by_id_items(catalog, &l.book_ids))
            .unwrap_or_default(),
        AutoMediaId::Book(_) | AutoMediaId::Chapter { .. } => Vec::new(),
    }
}

pub fn search_items_from(catalog: &AutoCatalogSnapshot, query: &str) -> Vec<AutoBrowseItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return continue_items(catalog, None)
            .into_iter()
            .filter(|item| item.playable)
            .take(25)
            .collect();
    }
    let search = SearchQuery::new(trimmed);
    let folded_query = fold_text(trimmed);
    let mut ranked: Vec<(bool, usize)> = Vec::new();
    for (idx, book) in catalog.books.iter().enumerate() {
        if book.ebook_only || (book.source_kind == SourceKind::Demo && !catalog.demo_mode) {
            continue;
        }
        if search.matches(book) {
            let title = fold_text(&book.title);
            let in_title = folded_query.split_whitespace().all(|w| title.contains(w));
            ranked.push((!in_title, idx));
        }
    }
    ranked.sort_by_key(|&(not_title, idx)| (not_title, idx));
    ranked
        .into_iter()
        .take(50)
        .map(|(_, idx)| book_item(catalog, &catalog.books[idx], None))
        .collect()
}

pub fn build_queue(
    catalog: &AutoCatalogSnapshot,
    active_book: Option<&Book>,
    chapter_index: Option<usize>,
) -> (
    String,
    Vec<AutoQueueEntry>,
    Vec<(i64, AutoQueueTarget)>,
    i64,
) {
    if !catalog.queue_ids.is_empty() {
        let mut entries = Vec::new();
        let mut targets = Vec::new();
        for (idx, id) in catalog.queue_ids.iter().enumerate() {
            if let Some(book) = catalog.books.iter().find(|b| &b.id == id && !b.ebook_only) {
                let qid = (idx as i64) + 1;
                entries.push(AutoQueueEntry {
                    queue_id: qid,
                    media_id: AutoMediaId::book_media_id(&book.id),
                    title: book.title.clone(),
                    subtitle: book.author.clone(),
                    cover_book_id: book.has_cover.then(|| book.id.clone()),
                });
                targets.push((qid, AutoQueueTarget::Book(book.id.clone())));
            }
        }
        if !entries.is_empty() {
            return (crate::t!("library.up_next").into(), entries, targets, -1);
        }
    }

    if let Some(book) = active_book
        && book.chapters.len() > 1
    {
        let mut entries = Vec::with_capacity(book.chapters.len());
        let mut targets = Vec::with_capacity(book.chapters.len());
        let mut active_qid = -1;
        for (idx, ch) in book.chapters.iter().enumerate() {
            let qid = (idx as i64) + 10_000;
            if chapter_index == Some(idx) {
                active_qid = qid;
            }
            entries.push(AutoQueueEntry {
                queue_id: qid,
                media_id: AutoMediaId::chapter_media_id(&book.id, idx),
                title: ch.title.clone(),
                subtitle: fmt_hms(ch.start),
                cover_book_id: book.has_cover.then(|| book.id.clone()),
            });
            targets.push((
                qid,
                AutoQueueTarget::Chapter {
                    book_id: book.id.clone(),
                    index: idx,
                },
            ));
        }
        return (
            crate::t!("book.chapters").into(),
            entries,
            targets,
            active_qid,
        );
    }

    (String::new(), Vec::new(), Vec::new(), -1)
}

fn active_book_and_chapters<'a>(
    catalog: &'a AutoCatalogSnapshot,
    active_book_id: Option<&str>,
) -> Option<(&'a Book, &'a [Chapter])> {
    let book = catalog
        .active_book
        .as_ref()
        .or_else(|| active_book_id.and_then(|id| catalog.books.iter().find(|b| b.id == id)))?;
    let chapters = if !book.chapters.is_empty() {
        book.chapters.as_slice()
    } else if let Some(cached) = catalog.detail_chapters.get(&book.id) {
        cached.as_slice()
    } else {
        &[]
    };
    Some((book, chapters))
}

fn root_tabs(catalog: &AutoCatalogSnapshot, active_book_id: Option<&str>) -> Vec<AutoBrowseItem> {
    let playable_count = playable_books(catalog).count();
    if playable_count == 0 && active_book_id.is_none() {
        return Vec::new();
    }
    vec![
        folder_item(
            AUTO_TAB_CONTINUE,
            crate::t!("home.continue_listening").into(),
            None,
            None,
        ),
        folder_item(
            AUTO_TAB_LIBRARY,
            crate::t!("tab.library").into(),
            Some(crate::tp!("count.titles", playable_count)),
            None,
        ),
        folder_item(AUTO_TAB_LISTS, crate::t!("subtab.lists").into(), None, None),
        folder_item(
            AUTO_TAB_RECENT,
            crate::t!("home.recently_added").into(),
            None,
            None,
        ),
    ]
}

fn continue_items(
    catalog: &AutoCatalogSnapshot,
    active_book_id: Option<&str>,
) -> Vec<AutoBrowseItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    if let Some((active, chapters)) = active_book_and_chapters(catalog, active_book_id)
        && !active.ebook_only
    {
        seen.insert(active.id.clone());
        items.push(book_item(
            catalog,
            active,
            Some(crate::t!("home.continue_listening").into()),
        ));
        if !chapters.is_empty() {
            items.push(folder_item(
                AUTO_CHAPTERS_ID,
                crate::t!("book.chapters").into(),
                Some(active.title.clone()),
                active.has_cover.then(|| active.id.clone()),
            ));
        }
    }

    let mut in_progress: Vec<usize> = catalog
        .books
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            !b.ebook_only
                && (b.source_kind != SourceKind::Demo || catalog.demo_mode)
                && b.in_progress()
                && !seen.contains(&b.id)
        })
        .map(|(i, _)| i)
        .collect();
    SortBy::RecentActivity.sort_indices(&catalog.books, &mut in_progress);
    for idx in in_progress {
        let book = &catalog.books[idx];
        seen.insert(book.id.clone());
        items.push(book_item(catalog, book, None));
    }

    if items.is_empty() {
        items.extend(recent_items(catalog).into_iter().take(12));
    }
    items
}

fn library_items(catalog: &AutoCatalogSnapshot) -> Vec<AutoBrowseItem> {
    let mut indices: Vec<usize> = playable_books(catalog).map(|(i, _)| i).collect();
    catalog.sort_by.sort_indices(&catalog.books, &mut indices);
    indices
        .into_iter()
        .map(|i| book_item(catalog, &catalog.books[i], None))
        .collect()
}

fn recent_items(catalog: &AutoCatalogSnapshot) -> Vec<AutoBrowseItem> {
    let mut indices: Vec<usize> = playable_books(catalog).map(|(i, _)| i).collect();
    SortBy::RecentlyAdded.sort_indices(&catalog.books, &mut indices);
    indices.truncate(MAX_RECENT_ITEMS);
    indices
        .into_iter()
        .map(|i| book_item(catalog, &catalog.books[i], None))
        .collect()
}

fn list_folders(
    catalog: &AutoCatalogSnapshot,
    active_book_id: Option<&str>,
) -> Vec<AutoBrowseItem> {
    let mut items = Vec::new();
    if let Some((book, chapters)) = active_book_and_chapters(catalog, active_book_id)
        && !chapters.is_empty()
    {
        items.push(folder_item(
            AUTO_CHAPTERS_ID,
            crate::t!("book.chapters").into(),
            Some(book.title.clone()),
            book.has_cover.then(|| book.id.clone()),
        ));
    }
    if !catalog.queue_ids.is_empty() {
        let count = books_by_id_items(catalog, &catalog.queue_ids).len();
        if count > 0 {
            items.push(folder_item(
                AUTO_QUEUE_ID,
                crate::t!("library.up_next").into(),
                Some(crate::tp!("count.titles", count)),
                None,
            ));
        }
    }
    let downloaded_count = downloaded_items(catalog).len();
    if downloaded_count > 0 {
        items.push(folder_item(
            AUTO_DOWNLOADED_ID,
            crate::t!("auto.downloaded").into(),
            Some(crate::tp!("count.titles", downloaded_count)),
            None,
        ));
    }
    if !catalog.favorite_ids.is_empty() {
        let count = books_by_id_items(catalog, &catalog.favorite_ids).len();
        if count > 0 {
            items.push(folder_item(
                AUTO_FAVORITES_ID,
                crate::t!("auto.favorites").into(),
                Some(crate::tp!("count.titles", count)),
                None,
            ));
        }
    }
    let series = series_folder_items(catalog);
    if !series.is_empty() {
        items.push(folder_item(
            AUTO_SERIES_LIST_ID,
            crate::t!("auto.series").into(),
            Some(crate::tp!("count.series", series.len())),
            None,
        ));
    }
    let authors = author_folder_items(catalog);
    if !authors.is_empty() {
        items.push(folder_item(
            AUTO_AUTHORS_LIST_ID,
            crate::t!("auto.authors").into(),
            Some(crate::tp!("count.authors", authors.len())),
            None,
        ));
    }
    for list in &catalog.custom_lists {
        let count = books_by_id_items(catalog, &list.book_ids).len();
        if count > 0 {
            items.push(folder_item(
                format!("oa:list:{}", list.id),
                list.name.clone(),
                Some(crate::tp!("count.titles", count)),
                None,
            ));
        }
    }
    items
}

fn downloaded_items(catalog: &AutoCatalogSnapshot) -> Vec<AutoBrowseItem> {
    let mut indices: Vec<usize> = playable_books(catalog)
        .filter(|(_, b)| catalog.on_device_ids.contains(&b.id))
        .map(|(i, _)| i)
        .collect();
    catalog.sort_by.sort_indices(&catalog.books, &mut indices);
    indices
        .into_iter()
        .map(|i| book_item(catalog, &catalog.books[i], None))
        .collect()
}

fn active_chapter_items(
    catalog: &AutoCatalogSnapshot,
    active_book_id: Option<&str>,
) -> Vec<AutoBrowseItem> {
    let Some((book, chapters)) = active_book_and_chapters(catalog, active_book_id) else {
        return Vec::new();
    };
    chapters
        .iter()
        .enumerate()
        .map(|(index, ch)| AutoBrowseItem {
            media_id: AutoMediaId::chapter_media_id(&book.id, index),
            title: ch.title.clone(),
            subtitle: Some(fmt_hms(ch.start)),
            description: Some(book.title.clone()),
            browsable: false,
            playable: true,
            cover_book_id: book.has_cover.then(|| book.id.clone()),
            download_status: download_status_for(catalog, book),
            playback_status: PLAYBACK_STATUS_NOT_PLAYED,
            completion_pct: None,
            group_title: None,
        })
        .collect()
}

fn series_folder_items(catalog: &AutoCatalogSnapshot) -> Vec<AutoBrowseItem> {
    let mut groups: BTreeMap<String, (usize, Option<String>)> = BTreeMap::new();
    for (_, book) in playable_books(catalog) {
        if let Some(series) = book.series_base() {
            let entry = groups
                .entry(series.to_owned())
                .or_insert_with(|| (0, book.has_cover.then(|| book.id.clone())));
            entry.0 += 1;
            if entry.1.is_none() && book.has_cover {
                entry.1 = Some(book.id.clone());
            }
        }
    }
    groups
        .into_iter()
        .map(|(name, (count, cover))| {
            folder_item(
                format!("oa:series:{name}"),
                name,
                Some(crate::tp!("count.titles", count)),
                cover,
            )
        })
        .collect()
}

fn series_book_items(catalog: &AutoCatalogSnapshot, name: &str) -> Vec<AutoBrowseItem> {
    playable_books(catalog)
        .filter(|(_, b)| b.series_base() == Some(name))
        .map(|(_, b)| book_item(catalog, b, None))
        .collect()
}

fn author_folder_items(catalog: &AutoCatalogSnapshot) -> Vec<AutoBrowseItem> {
    let mut groups: BTreeMap<String, (usize, Option<String>)> = BTreeMap::new();
    for (_, book) in playable_books(catalog) {
        let author = book.author.trim();
        if !author.is_empty() {
            let entry = groups
                .entry(author.to_owned())
                .or_insert_with(|| (0, book.has_cover.then(|| book.id.clone())));
            entry.0 += 1;
            if entry.1.is_none() && book.has_cover {
                entry.1 = Some(book.id.clone());
            }
        }
    }
    groups
        .into_iter()
        .map(|(name, (count, cover))| {
            folder_item(
                format!("oa:author:{name}"),
                name,
                Some(crate::tp!("count.titles", count)),
                cover,
            )
        })
        .collect()
}

fn author_book_items(catalog: &AutoCatalogSnapshot, name: &str) -> Vec<AutoBrowseItem> {
    playable_books(catalog)
        .filter(|(_, b)| b.author.trim() == name)
        .map(|(_, b)| book_item(catalog, b, None))
        .collect()
}

fn books_by_id_items(catalog: &AutoCatalogSnapshot, ids: &[String]) -> Vec<AutoBrowseItem> {
    ids.iter()
        .filter_map(|id| {
            catalog
                .books
                .iter()
                .find(|b| &b.id == id && !b.ebook_only)
                .map(|b| book_item(catalog, b, None))
        })
        .collect()
}

fn playable_books(catalog: &AutoCatalogSnapshot) -> impl Iterator<Item = (usize, &Book)> {
    catalog
        .books
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.ebook_only && (b.source_kind != SourceKind::Demo || catalog.demo_mode))
}

fn download_status_for(catalog: &AutoCatalogSnapshot, book: &Book) -> i64 {
    if catalog.on_device_ids.contains(&book.id) {
        DOWNLOAD_STATUS_DOWNLOADED
    } else if catalog.downloading_ids.contains(&book.id) {
        DOWNLOAD_STATUS_DOWNLOADING
    } else {
        DOWNLOAD_STATUS_NOT_DOWNLOADED
    }
}

fn folder_item(
    media_id: impl Into<String>,
    title: String,
    subtitle: Option<String>,
    cover_book_id: Option<String>,
) -> AutoBrowseItem {
    AutoBrowseItem {
        media_id: media_id.into(),
        title,
        subtitle,
        description: None,
        browsable: true,
        playable: false,
        cover_book_id,
        download_status: DOWNLOAD_STATUS_NOT_DOWNLOADED,
        playback_status: PLAYBACK_STATUS_NOT_PLAYED,
        completion_pct: None,
        group_title: None,
    }
}

fn book_item(
    catalog: &AutoCatalogSnapshot,
    book: &Book,
    group_title: Option<String>,
) -> AutoBrowseItem {
    let on_device = catalog.on_device_ids.contains(&book.id);
    let playback_status = if book.finished {
        PLAYBACK_STATUS_PLAYED
    } else if book.in_progress() {
        PLAYBACK_STATUS_PARTIAL
    } else {
        PLAYBACK_STATUS_NOT_PLAYED
    };
    let completion_pct = if book.finished {
        Some(1.0)
    } else if book.in_progress() {
        Some(book.progress())
    } else {
        None
    };

    let mut sub_parts = Vec::new();
    if !book.author.trim().is_empty() {
        sub_parts.push(book.author.trim().to_owned());
    }
    if book.source_kind == SourceKind::Server && !catalog.online && !on_device {
        sub_parts.push(crate::t!("auto.offline_unavailable").into());
    } else if book.source_kind == SourceKind::Server
        && catalog.signed_out_sources.contains(&book.source_id)
        && !on_device
    {
        sub_parts.push(crate::t!("toast.sign_in_reconnect").into());
    } else if book.duration > 0.0 {
        let remaining = (book.duration - book.position).max(0.0);
        if book.in_progress() && remaining > 60.0 {
            sub_parts.push(crate::model::fmt_remaining(remaining));
        } else {
            sub_parts.push(fmt_hms(book.duration));
        }
    }

    AutoBrowseItem {
        media_id: AutoMediaId::book_media_id(&book.id),
        title: book.title.clone(),
        subtitle: (!sub_parts.is_empty()).then(|| sub_parts.join(" · ")),
        description: (!book.series.trim().is_empty()).then(|| book.series.clone()),
        browsable: false,
        playable: true,
        cover_book_id: book.has_cover.then(|| book.id.clone()),
        download_status: download_status_for(catalog, book),
        playback_status,
        completion_pct,
        group_title,
    }
}
