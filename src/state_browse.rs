//! Browse state: the filter sheet's facets, where "Show in library" lands, and search that
//! combines the loaded catalog with the server's own search.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use hobel::Tx;

use super::State;
use super::storage::background;
use crate::model::{AppTab, Book, Facets, LibrarySubTab, Route, SearchQuery, fold_text};

/// Wait after the last keystroke before the server is asked.
const DEBOUNCE: f64 = 0.35;

/// Why a search result list may be incomplete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchLimit {
    /// The server was not asked because the device is offline: only the loaded catalog was searched.
    Offline,
    /// A server did not answer: its own matches are missing.
    ServerFailed,
}

#[derive(Default)]
pub struct BrowseState {
    pub facets: Facets,
    /// The source the search tab is limited to; `None` searches every enabled source.
    pub search_source: Option<String>,
    /// The book "Show in library" brought into view.
    pub highlight: Option<String>,
    reveal: Option<String>,
    remote: Remote,
    cache: RefCell<Option<Cache>>,
}

/// The server hits for one query and source scope. A response that arrives after the query or
/// scope changed carries an old `generation` and is dropped.
#[derive(Default)]
struct Remote {
    query: String,
    source: Option<String>,
    generation: u64,
    due: Option<f64>,
    pending: usize,
    failed: bool,
    asked_offline: bool,
    hits: HashSet<String>,
    version: u64,
}

struct Cache {
    key: (String, Option<String>, usize, usize, u64),
    results: Arc<Vec<usize>>,
}

fn normalized(text: &str) -> String {
    fold_text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl State {
    fn in_search_scope(&self, book: &Book) -> bool {
        self.browse.search_source.as_deref().is_none_or(|source| {
            book.source_id == source
                || self
                    .server_copies
                    .get(&book.id)
                    .is_some_and(|copy| copy.source_id == source)
        })
    }

    /// The indexes of the books the search tab shows: those whose own text matches, plus the ones
    /// the server's search found, within the chosen source. Best title matches come first.
    pub fn search_results(&self) -> Arc<Vec<usize>> {
        let query = normalized(&self.search.text);
        if query.is_empty() {
            return Arc::default();
        }
        let remote = &self.browse.remote;
        let remote_current = remote.query == query && remote.source == self.browse.search_source;
        let key = (
            query.clone(),
            self.browse.search_source.clone(),
            Arc::as_ptr(&self.books) as usize,
            self.books.len(),
            if remote_current {
                remote.version
            } else {
                u64::MAX
            },
        );
        if let Some(cache) = self.browse.cache.borrow().as_ref()
            && cache.key == key
        {
            return cache.results.clone();
        }
        let search = SearchQuery::new(&query);
        let mut found: Vec<(bool, usize)> = Vec::new();
        for (index, book) in self.books.iter().enumerate() {
            if !self.in_search_scope(book) {
                continue;
            }
            let remote_hit = remote_current
                && (remote.hits.contains(&book.id)
                    || (book.is_episode()
                        && book.remote_id.as_ref().is_some_and(|r| {
                            remote.hits.contains(&format!("{}:{r}", book.source_id))
                        }))
                    || self
                        .server_copies
                        .get(&book.id)
                        .is_some_and(|copy| remote.hits.contains(&copy.id)));
            if remote_hit || search.matches(book) {
                let title = fold_text(&book.title);
                let in_title = query.split(' ').all(|word| title.contains(word));
                found.push((!in_title, index));
            }
        }
        found.sort_by_key(|&(rank, index)| (rank, index));
        let results = Arc::new(
            found
                .into_iter()
                .map(|(_, index)| index)
                .collect::<Vec<_>>(),
        );
        *self.browse.cache.borrow_mut() = Some(Cache {
            key,
            results: results.clone(),
        });
        results
    }

    /// Whether the current results may be missing matches, and why.
    pub fn search_limit(&self) -> Option<SearchLimit> {
        let query = normalized(&self.search.text);
        let remote = &self.browse.remote;
        if query.is_empty() || !self.searches_a_server() {
            return None;
        }
        if remote.asked_offline || !self.network_status.online() {
            return Some(SearchLimit::Offline);
        }
        (remote.query == query && remote.source == self.browse.search_source && remote.failed)
            .then_some(SearchLimit::ServerFailed)
    }

    fn searches_a_server(&self) -> bool {
        self.server_sources.iter().any(|server| {
            server.enabled
                && self
                    .browse
                    .search_source
                    .as_deref()
                    .is_none_or(|source| source == server.id)
        })
    }

    /// Whether the server's answer for the current query is still on its way.
    pub fn search_pending(&self) -> bool {
        self.browse.remote.pending > 0 || self.browse.remote.due.is_some()
    }

    pub fn set_search_source(&mut self, source: Option<String>) {
        self.browse.search_source = source;
    }

    /// Starts the server search once typing pauses; call every frame.
    pub(super) fn poll_search(&mut self, now: f64, tx: &mut Tx) -> bool {
        let query = normalized(&self.search.text);
        if let Some(source) = self.browse.search_source.as_deref()
            && !self
                .enabled_sources()
                .iter()
                .any(|enabled| enabled.id == source)
        {
            self.browse.search_source = None;
        }
        let source = self.browse.search_source.clone();
        let online = self.network_status.online();
        let remote = &mut self.browse.remote;
        let back_online = remote.asked_offline && online && remote.due.is_none();
        let mut changed = false;
        if query != remote.query || source != remote.source || back_online {
            remote.generation += 1;
            remote.query = query.clone();
            remote.source = source.clone();
            remote.hits.clear();
            remote.version += 1;
            remote.pending = 0;
            remote.failed = false;
            remote.asked_offline = false;
            remote.due = (!query.is_empty()).then_some(now + DEBOUNCE);
            if let Some(due) = remote.due {
                tx.wake_at(due);
            }
            changed = true;
        }
        match remote.due {
            Some(due) if now >= due => {
                remote.due = None;
                let text = self.search.text.trim().to_owned();
                self.search_servers(&text, source, online);
                true
            }
            _ => changed,
        }
    }

    fn search_servers(&mut self, text: &str, source: Option<String>, online: bool) {
        let targets: Vec<(String, String)> = self
            .server_sources
            .iter()
            .filter(|server| server.enabled && source.as_deref().is_none_or(|id| id == server.id))
            .filter_map(|server| Some((server.id.clone(), server.library_id.clone()?)))
            .collect();
        if targets.is_empty() {
            return;
        }
        if !online {
            self.browse.remote.asked_offline = true;
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let generation = self.browse.remote.generation;
        for (source_id, library_id) in targets {
            let Some(client) = self.client_for(&source_id) else {
                self.browse.remote.failed = true;
                continue;
            };
            self.browse.remote.pending += 1;
            let handle = handle.clone();
            let text = text.to_owned();
            let started = background("search", async move {
                let result = client.search_library(&library_id, &text).await;
                handle.update_if(move |state, _| {
                    let remote = &mut state.browse.remote;
                    if remote.generation != generation {
                        return false;
                    }
                    remote.pending = remote.pending.saturating_sub(1);
                    match result {
                        Ok(ids) => {
                            remote
                                .hits
                                .extend(ids.into_iter().map(|id| format!("{source_id}:{id}")));
                            remote.version += 1;
                        }
                        Err(_) => remote.failed = true,
                    }
                    true
                });
            });
            if !started {
                self.browse.remote.pending -= 1;
                self.browse.remote.failed = true;
            }
        }
    }

    /// Opens the library at `id`: the Audiobooks list with every filter that would hide the book
    /// cleared, the book highlighted and scrolled into view.
    pub fn show_in_library(&mut self, id: &str) {
        self.active_dialog = None;
        self.nav.pop_to_root();
        self.select_tab(AppTab::Library);
        if let Some(book) = self.book(id).cloned()
            && book.is_episode()
        {
            self.library_subtab = LibrarySubTab::Podcasts;
            if let Some(show_id) = book.remote_id {
                self.nav.push(Route::PodcastShow(book.source_id, show_id));
            }
            self.browse.highlight = Some(id.to_owned());
            self.browse.reveal = Some(id.to_owned());
            return;
        }
        self.library_subtab = LibrarySubTab::Audiobooks;
        let Some(hidden) = self.book(id).map(|book| !self.book_passes(book, None)) else {
            return;
        };
        if hidden {
            self.clear_filters();
        }
        self.browse.highlight = Some(id.to_owned());
        self.browse.reveal = Some(id.to_owned());
    }

    /// Scrolls the revealed book into view once the list is on screen.
    pub(super) fn poll_reveal(&mut self, tx: &mut Tx) {
        if let Some(id) = self.browse.reveal.take() {
            tx.scroll_center(id);
        }
    }

    /// Whether the details of book `id` are the screen on top, so opening them again would only
    /// stack a copy.
    pub fn already_showing(&self, id: &str) -> bool {
        matches!(self.nav.current(), Route::BookDetail(current) if current == id)
    }
}
