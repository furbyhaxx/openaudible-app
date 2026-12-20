use std::collections::HashSet;
use std::sync::Arc;

use hobel::{ShareRequest, ShareResult, TextEdit, Tx};
use hobel_kit::SheetDetent;

use super::storage::background;
use super::{ActiveDialog, PlayerPanel, State};
use crate::model::{
    Book, BookFilter, Bookmark, CollectionKind, CustomList, FacetKind, ListSurface, SortBy,
    compare_series_books, fmt_hms, fold_text,
};
use crate::sources::SourceKind;

impl State {
    pub fn cards(&self, surface: ListSurface) -> bool {
        match surface {
            ListSurface::Books => self.grid_mode,
            ListSurface::Series => self.series_cards,
            ListSurface::Authors => self.author_cards,
            ListSurface::Narrators => self.narrator_cards,
            ListSurface::Genres => self.genre_cards,
            ListSurface::Collection => self.collection_cards,
            ListSurface::Search => self.search_cards,
        }
    }

    pub fn toggle_cards(&mut self, surface: ListSurface) {
        match surface {
            ListSurface::Books => self.grid_mode = !self.grid_mode,
            ListSurface::Series => self.series_cards = !self.series_cards,
            ListSurface::Authors => self.author_cards = !self.author_cards,
            ListSurface::Narrators => self.narrator_cards = !self.narrator_cards,
            ListSurface::Genres => self.genre_cards = !self.genre_cards,
            ListSurface::Collection => self.collection_cards = !self.collection_cards,
            ListSurface::Search => self.search_cards = !self.search_cards,
        }
        self.save_preferences();
    }

    pub fn set_sort(&mut self, sort: SortBy) {
        self.sort_by = sort;
        self.active_dialog = None;
        self.browse.highlight = None;
        self.save_preferences();
    }

    pub fn set_progress_filter(&mut self, filter: BookFilter) {
        self.filter = filter;
        self.browse.highlight = None;
    }

    /// Chooses `value` of a facet, or drops the choice when it is already chosen.
    pub fn toggle_facet(&mut self, kind: FacetKind, value: &str) {
        let chosen = self
            .browse
            .facets
            .get(kind)
            .is_some_and(|c| fold_text(c) == fold_text(value));
        self.browse
            .facets
            .set(kind, (!chosen).then(|| value.to_owned()));
        self.browse.highlight = None;
    }

    pub fn set_downloaded_filter(&mut self, downloaded: Option<bool>) {
        self.browse.facets.downloaded = downloaded;
        self.browse.highlight = None;
    }

    /// How many criteria narrow the library list: progress, source and the sheet's facets.
    pub fn active_filter_count(&self) -> usize {
        usize::from(self.filter != BookFilter::All)
            + usize::from(self.source_filter.is_some())
            + self.browse.facets.count()
    }

    pub fn clear_filters(&mut self) {
        self.filter = BookFilter::All;
        self.source_filter = None;
        self.browse.facets.clear();
        self.browse.highlight = None;
    }

    pub fn toggle_select_mode(&mut self) {
        self.select_mode = !self.select_mode;
        if !self.select_mode {
            self.selected_books.clear();
        }
    }

    pub fn toggle_book_selected(&mut self, id: &str) {
        if !self.selected_books.remove(id) {
            self.selected_books.insert(id.to_owned());
        }
    }

    pub fn play_next(&mut self, id: String, tx: &mut Tx) {
        if self.book(&id).is_some_and(|b| b.ebook_only) {
            return;
        }
        self.queue.retain(|q| q != &id);
        self.queue.insert(0, id);
        self.active_dialog = None;
        self.save_preferences();
        self.toast(crate::t!("toast.added_play_next"), tx);
    }

    pub fn add_to_queue(&mut self, ids: Vec<String>, tx: &mut Tx) {
        let mut added = 0usize;
        for id in ids {
            if self.book(&id).is_some_and(|b| b.ebook_only) {
                continue;
            }
            if !self.queue.contains(&id) {
                self.queue.push(id);
                added += 1;
            }
        }
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.save_preferences();
        if added == 1 {
            self.toast(crate::t!("toast.added_up_next"), tx);
        } else if added > 1 {
            self.toast(crate::tf!("toast.added_many_up_next", "count" => added), tx);
        } else {
            self.toast(crate::t!("toast.already_up_next"), tx);
        }
    }

    pub fn remove_from_queue(&mut self, id: &str, tx: &mut Tx) {
        self.remove_from_collection(ListTarget::Queue, &[id.to_owned()], tx);
    }

    pub fn toggle_favorite(&mut self, id: &str, tx: &mut Tx) {
        if self.is_favorite(id) {
            self.remove_from_collection(ListTarget::Favorites, &[id.to_owned()], tx);
        } else {
            self.add_books_to_favorites(vec![id.to_owned()], tx);
        }
        self.active_dialog = None;
    }

    /// Adds `ids` to Favorites in the given order and persists the result like a single favourite.
    pub fn add_books_to_favorites(&mut self, ids: Vec<String>, tx: &mut Tx) {
        let mut added = 0usize;
        for id in ids {
            if !self.favorites.contains(&id) {
                self.favorites.push(id);
                added += 1;
            }
        }
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.save_preferences();
        match added {
            0 => self.toast(crate::t!("toast.already_favorites"), tx),
            1 => self.toast(crate::t!("toast.added_favorites"), tx),
            count => self.toast(
                crate::tf!("toast.added_many_favorites", "count" => count),
                tx,
            ),
        }
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f == id)
    }

    pub fn mark_finished(&mut self, ids: Vec<String>, finished: bool, tx: &mut Tx) {
        let mut count = 0usize;
        for id in &ids {
            if let Some(book) = self.book(id).cloned() {
                if book.ebook_only {
                    let (loc, prog) = if finished {
                        (book.ebook_location.clone(), 1.0)
                    } else {
                        (None, 0.0)
                    };
                    self.record_ebook_progress(id, loc, prog, Some(finished));
                    count += 1;
                    continue;
                }
                if self.is_loaded(id) {
                    let final_pos = finished.then_some(book.duration);
                    self.close_active_session_at(tx.clock(), final_pos);
                }
                let position = if finished { book.duration } else { 0.0 };
                self.sync_explicit_progress(id.clone(), position, finished);
            }
        }
        let books = Arc::make_mut(&mut self.books);
        for id in &ids {
            if let Some(book) = books.iter_mut().find(|b| b.id == *id) {
                if book.ebook_only {
                    continue;
                }
                book.finished = finished;
                book.position = if finished { book.duration } else { 0.0 };
                count += 1;
            }
            if let Some(detail) = self.detail_cache.get_mut(id) {
                if detail.ebook_only {
                    continue;
                }
                detail.finished = finished;
                detail.position = if finished { detail.duration } else { 0.0 };
            }
            if let Some(copy) = self.server_copies.get_mut(id) {
                if copy.ebook_only {
                    continue;
                }
                copy.finished = finished;
                copy.position = if finished { copy.duration } else { 0.0 };
                if let Some(slot) = self
                    .source_books
                    .get_mut(&copy.source_id)
                    .and_then(|books| books.iter_mut().find(|b| b.id == copy.id))
                {
                    slot.finished = copy.finished;
                    slot.position = copy.position;
                }
            }
        }
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        if count > 0 {
            let msg = match (count, finished) {
                (1, true) => crate::t!("toast.marked_finished").into(),
                (1, false) => crate::t!("toast.marked_unfinished").into(),
                (n, true) => crate::tf!("toast.marked_many_finished", "count" => n),
                (n, false) => crate::tf!("toast.marked_many_unfinished", "count" => n),
            };
            self.toast(msg, tx);
        }
    }

    /// Creates the list named in the dialog. Books carried by the `NewList` dialog are added to it
    /// in the same step so "Add to List -> Create New List" never drops the selection.
    pub fn create_list(&mut self, tx: &mut Tx) {
        let name = self.list_name_input.text.trim().to_owned();
        if name.is_empty() {
            self.toast(crate::t!("toast.enter_list_name"), tx);
            return;
        }
        let pending = match &self.active_dialog {
            Some(ActiveDialog::NewList(ids)) => ids.clone(),
            _ => Vec::new(),
        };
        let mut book_ids: Vec<String> = Vec::with_capacity(pending.len());
        for id in pending {
            if !book_ids.contains(&id) {
                book_ids.push(id);
            }
        }
        let count = book_ids.len();
        let id = self.alloc_id("list");
        self.custom_lists.push(CustomList {
            id,
            name: name.clone(),
            book_ids,
        });
        self.list_name_input = TextEdit::new("");
        self.active_dialog = None;
        if count > 0 {
            self.select_mode = false;
            self.selected_books.clear();
        }
        self.save_preferences();
        if count == 0 {
            self.toast(crate::tf!("toast.created_list", "name" => name), tx);
        } else {
            self.toast(
                crate::tf!("toast.created_list_with", "name" => name, "count" => count),
                tx,
            );
        }
    }

    pub fn rename_list(&mut self, list_id: &str, tx: &mut Tx) {
        let name = self.list_name_input.text.trim().to_owned();
        if name.is_empty() {
            self.toast(crate::t!("toast.enter_list_name"), tx);
            return;
        }
        if let Some(list) = self.custom_lists.iter_mut().find(|l| l.id == list_id) {
            list.name = name.clone();
            self.save_preferences();
            self.toast(crate::tf!("toast.renamed_list", "name" => name), tx);
        }
        self.list_name_input = TextEdit::new("");
        self.active_dialog = None;
    }

    pub fn delete_list(&mut self, list_id: &str, tx: &mut Tx) {
        self.custom_lists.retain(|l| l.id != list_id);
        self.save_preferences();
        self.toast(crate::t!("toast.list_deleted"), tx);
    }

    pub fn add_books_to_list(&mut self, list_id: &str, book_ids: Vec<String>, tx: &mut Tx) {
        let mut list_name = None;
        if let Some(list) = self.custom_lists.iter_mut().find(|l| l.id == list_id) {
            for id in book_ids {
                if !list.book_ids.contains(&id) {
                    list.book_ids.push(id);
                }
            }
            list_name = Some(list.name.clone());
        }
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        if let Some(name) = list_name {
            self.save_preferences();
            self.toast(crate::tf!("toast.added_to_list", "name" => name), tx);
        }
    }

    pub fn open_add_selected_to_list(&mut self) {
        let ids = self.selected_ids_in_order();
        if !ids.is_empty() {
            self.active_dialog = Some(ActiveDialog::AddToList(ids));
        }
    }

    /// Selected books in the order the library shows them, so bulk actions never depend on hash
    /// iteration. Selected books hidden by the current filter follow, sorted by id.
    pub fn selected_ids_in_order(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .filtered_sorted_books()
            .into_iter()
            .map(|index| &self.books[index].id)
            .filter(|id| self.selected_books.contains(*id))
            .cloned()
            .collect();
        let shown: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut hidden: Vec<String> = self
            .selected_books
            .iter()
            .filter(|id| !shown.contains(id.as_str()))
            .cloned()
            .collect();
        hidden.sort();
        ids.extend(hidden);
        ids
    }

    /// Removes one book from a custom list, with an undo on the confirmation toast.
    pub fn remove_from_list(&mut self, list_id: &str, book_id: &str, tx: &mut Tx) {
        self.remove_from_collection(
            ListTarget::Custom(list_id.to_owned()),
            &[book_id.to_owned()],
            tx,
        );
    }

    /// Removes the selected books from an editable collection page and leaves selection mode.
    pub fn remove_selected_from_collection(&mut self, kind: &CollectionKind, tx: &mut Tx) {
        let Some(target) = ListTarget::of(kind) else {
            return;
        };
        let ids: Vec<String> = self
            .collection_members(&target)
            .map(|members| {
                members
                    .iter()
                    .filter(|id| self.selected_books.contains(*id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.select_mode = false;
        self.selected_books.clear();
        self.remove_from_collection(target, &ids, tx);
    }

    fn collection_members(&self, target: &ListTarget) -> Option<&Vec<String>> {
        match target {
            ListTarget::Favorites => Some(&self.favorites),
            ListTarget::Queue => Some(&self.queue),
            ListTarget::Custom(id) => self
                .custom_lists
                .iter()
                .find(|list| &list.id == id)
                .map(|list| &list.book_ids),
        }
    }

    fn collection_members_mut(&mut self, target: &ListTarget) -> Option<&mut Vec<String>> {
        match target {
            ListTarget::Favorites => Some(&mut self.favorites),
            ListTarget::Queue => Some(&mut self.queue),
            ListTarget::Custom(id) => self
                .custom_lists
                .iter_mut()
                .find(|list| &list.id == id)
                .map(|list| &mut list.book_ids),
        }
    }

    fn remove_from_collection(&mut self, target: ListTarget, ids: &[String], tx: &mut Tx) {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let Some(members) = self.collection_members_mut(&target) else {
            return;
        };
        let mut entries = Vec::new();
        let mut kept = Vec::with_capacity(members.len());
        for (index, id) in std::mem::take(members).into_iter().enumerate() {
            if wanted.contains(id.as_str()) {
                entries.push((index, id));
            } else {
                kept.push(id);
            }
        }
        *members = kept;
        let count = entries.len();
        if count == 0 {
            return;
        }
        let message = match &target {
            ListTarget::Favorites if count == 1 => crate::t!("toast.removed_favorites").to_owned(),
            ListTarget::Favorites => {
                crate::tf!("toast.removed_many_favorites", "count" => count)
            }
            ListTarget::Queue if count == 1 => crate::t!("toast.removed_up_next").to_owned(),
            ListTarget::Queue => crate::tf!("toast.removed_many_up_next", "count" => count),
            ListTarget::Custom(list_id) => {
                let name = self
                    .custom_lists
                    .iter()
                    .find(|list| &list.id == list_id)
                    .map(|list| list.name.clone())
                    .unwrap_or_default();
                if count == 1 {
                    crate::tf!("toast.removed_from_list", "name" => name)
                } else {
                    crate::tf!("toast.removed_many_from_list", "name" => name, "count" => count)
                }
            }
        };
        self.save_preferences();
        self.toast(message, tx);
        self.toast_due = tx.clock() + UNDO_TOAST_SECONDS;
        tx.wake_at(self.toast_due);
        self.list_undo = Some(ListUndo { target, entries });
    }

    /// Puts back what the last removal took out, at the original positions.
    pub fn undo_list_removal(&mut self, tx: &mut Tx) {
        let Some(undo) = self.list_undo.take() else {
            return;
        };
        let Some(members) = self.collection_members_mut(&undo.target) else {
            return;
        };
        for (index, id) in undo.entries {
            if !members.contains(&id) {
                members.insert(index.min(members.len()), id);
            }
        }
        self.save_preferences();
        self.toast(crate::t!("toast.restored"), tx);
    }

    /// Stored members of a collection that exist in the current catalog, and those that do not
    /// (for example because their source is paused or removed).
    pub fn member_counts(&self, ids: &[String]) -> (usize, usize) {
        let available = ids.iter().filter(|id| self.book(id).is_some()).count();
        (available, ids.len() - available)
    }

    /// "N titles", plus how many stored members are unavailable right now.
    pub fn member_summary(&self, ids: &[String]) -> String {
        let (available, missing) = self.member_counts(ids);
        let titles = crate::tp!("count.titles", available);
        if missing == 0 {
            titles
        } else {
            format!("{titles} · {}", crate::tp!("count.unavailable", missing))
        }
    }

    pub(super) fn alloc_id(&mut self, prefix: &str) -> String {
        self.next_item_id += 1;
        format!("{prefix}-{}", self.next_item_id)
    }

    /// Restores the id counter and gives every list and clip a unique, non-empty id. Lists saved
    /// by older versions derived ids from their length and could collide; the first holder keeps
    /// the id and later ones get fresh ids with their membership intact.
    pub(super) fn repair_identities(&mut self, saved_counter: u64) {
        let highest = self
            .custom_lists
            .iter()
            .filter_map(|list| id_suffix(&list.id, "list-"))
            .chain(
                [
                    &self.bookmarks,
                    &self.storage.demo_bookmarks,
                    &self.storage.local_bookmarks,
                ]
                .into_iter()
                .flatten()
                .filter_map(|mark| id_suffix(&mark.id, "clip-")),
            )
            .chain(
                self.storage
                    .live_bookmarks
                    .iter()
                    .filter_map(|saved| id_suffix(&saved.bookmark.id, "clip-")),
            )
            .max()
            .unwrap_or(0);
        self.next_item_id = self.next_item_id.max(saved_counter).max(highest);

        let mut seen = HashSet::new();
        for index in 0..self.custom_lists.len() {
            let id = &self.custom_lists[index].id;
            if id.is_empty() || !seen.insert(id.clone()) {
                let fresh = self.alloc_id("list");
                seen.insert(fresh.clone());
                self.custom_lists[index].id = fresh;
            }
        }

        let mut seen = HashSet::new();
        let mut counter = self.next_item_id;
        for mark in self
            .storage
            .demo_bookmarks
            .iter_mut()
            .chain(self.storage.local_bookmarks.iter_mut())
            .chain(
                self.storage
                    .live_bookmarks
                    .iter_mut()
                    .map(|saved| &mut saved.bookmark),
            )
        {
            assign_bookmark_id(mark, &mut seen, &mut counter);
        }
        self.next_item_id = counter;
    }

    pub fn series_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        let mut slots: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (idx, book) in self.books.iter().enumerate() {
            if book.is_episode() {
                continue;
            }
            for entry in book.series_entries_resolved() {
                let key = fold_text(&entry.name);
                let slot = *slots.entry(key).or_insert_with(|| {
                    groups.push((entry.name.clone(), Vec::new()));
                    groups.len() - 1
                });
                if !groups[slot].1.contains(&idx) {
                    groups[slot].1.push(idx);
                }
            }
        }
        for (name, idxs) in &mut groups {
            idxs.sort_by(|&a, &b| {
                compare_series_books(&self.books[a], &self.books[b], name).then_with(|| a.cmp(&b))
            });
        }
        groups.sort_by(|(a, _), (b, _)| fold_text(a).cmp(&fold_text(b)).then_with(|| a.cmp(b)));
        groups
    }

    /// Books belonging to `series_name` ordered in reading order.
    pub fn series_books(&self, series_name: &str) -> Vec<usize> {
        let want = fold_text(series_name);
        if want.is_empty() {
            return Vec::new();
        }
        let mut idxs: Vec<usize> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                book.series_entries_resolved()
                    .iter()
                    .any(|entry| fold_text(&entry.name) == want)
                    .then_some(idx)
            })
            .collect();
        idxs.sort_by(|&a, &b| {
            compare_series_books(&self.books[a], &self.books[b], series_name)
                .then_with(|| a.cmp(&b))
        });
        idxs
    }

    /// Series groups ordered for Home continuation: active in-progress series first, then
    /// partially finished series with remaining volumes, ordered by most recent listen.
    pub fn continue_series_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups = self.series_groups();
        groups.sort_by(|(name_a, idxs_a), (name_b, idxs_b)| {
            let rank = |idxs: &[usize]| -> (u8, u64) {
                let in_prog = idxs.iter().any(|&i| self.books[i].in_progress());
                let any_finished = idxs.iter().any(|&i| self.books[i].finished);
                let any_unfinished = idxs.iter().any(|&i| !self.books[i].finished);
                let tier = if in_prog {
                    2
                } else if any_finished && any_unfinished {
                    1
                } else {
                    0
                };
                let last = idxs
                    .iter()
                    .map(|&i| self.books[i].last_listened_at)
                    .max()
                    .unwrap_or(0);
                (tier, last)
            };
            let ra = rank(idxs_a);
            let rb = rank(idxs_b);
            rb.0.cmp(&ra.0)
                .then_with(|| rb.1.cmp(&ra.1))
                .then_with(|| idxs_b.len().cmp(&idxs_a.len()))
                .then_with(|| fold_text(name_a).cmp(&fold_text(name_b)))
        });
        groups
    }

    /// The representative book for a series card: first in-progress book in reading order,
    /// otherwise first unfinished book in reading order, otherwise the first book.
    pub fn series_lead_book(&self, book_idxs: &[usize]) -> usize {
        book_idxs
            .iter()
            .copied()
            .find(|&idx| self.books[idx].in_progress())
            .or_else(|| {
                book_idxs
                    .iter()
                    .copied()
                    .find(|&idx| !self.books[idx].finished)
            })
            .unwrap_or_else(|| book_idxs.first().copied().unwrap_or(0))
    }

    fn grouped_facets(&self, extract: impl Fn(&Book) -> Vec<String>) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        let mut slots: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (idx, book) in self.books.iter().enumerate() {
            for value in extract(book) {
                let key = fold_text(&value);
                if key.is_empty() {
                    continue;
                }
                let slot = *slots.entry(key).or_insert_with(|| {
                    groups.push((value, Vec::new()));
                    groups.len() - 1
                });
                if !groups[slot].1.contains(&idx) {
                    groups[slot].1.push(idx);
                }
            }
        }
        groups.sort_by(|(a, _), (b, _)| fold_text(a).cmp(&fold_text(b)).then_with(|| a.cmp(b)));
        groups
    }

    pub fn author_groups(&self) -> Vec<(String, Vec<usize>)> {
        self.grouped_facets(|book| book.author_entries().into_iter().map(|c| c.name).collect())
    }

    pub fn narrator_groups(&self) -> Vec<(String, Vec<usize>)> {
        self.grouped_facets(|book| {
            book.narrator_entries()
                .into_iter()
                .map(|c| c.name)
                .collect()
        })
    }

    pub fn author_books(&self, name: &str) -> Vec<usize> {
        let want = fold_text(name);
        if want.is_empty() {
            return Vec::new();
        }
        self.books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                book.author_entries()
                    .iter()
                    .any(|c| fold_text(&c.name) == want)
                    .then_some(idx)
            })
            .collect()
    }

    pub fn narrator_books(&self, name: &str) -> Vec<usize> {
        let want = fold_text(name);
        if want.is_empty() {
            return Vec::new();
        }
        self.books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                book.narrator_entries()
                    .iter()
                    .any(|c| fold_text(&c.name) == want)
                    .then_some(idx)
            })
            .collect()
    }

    pub fn genre_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut groups = self.grouped_facets(Book::genre_entries);
        let unknown: Vec<usize> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| book.genre_entries().is_empty().then_some(idx))
            .collect();
        if !unknown.is_empty() {
            groups.push((crate::t!("browse.unknown_genre").to_owned(), unknown));
        }
        groups
    }

    pub fn genre_books(&self, name: &str) -> Vec<usize> {
        let want = fold_text(name);
        if want.is_empty() {
            return Vec::new();
        }
        let is_unknown = want == fold_text(crate::t!("browse.unknown_genre"))
            || want == "unknown genre"
            || want == "unbekanntes genre";
        self.books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                let genres = book.genre_entries();
                let matched = if is_unknown {
                    genres.is_empty()
                } else {
                    genres.iter().any(|g| fold_text(g) == want)
                };
                matched.then_some(idx)
            })
            .collect()
    }

    pub fn filtered_sorted_books(&self) -> Vec<usize> {
        let mut indexes: Vec<usize> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                (!book.is_episode() && self.book_passes(book, None)).then_some(idx)
            })
            .collect();
        self.sort_by.sort_indices(&self.books, &mut indexes);
        indexes
    }

    /// Whether the book meets every active library filter, except the chosen value of `skip`.
    pub fn book_passes(&self, book: &Book, skip: Option<FacetKind>) -> bool {
        let source_ok = self.source_filter.as_deref().is_none_or(|src| {
            book.source_id == src
                || self
                    .server_copies
                    .get(&book.id)
                    .is_some_and(|copy| copy.source_id == src)
        });
        source_ok
            && self.filter.includes(book)
            && self
                .browse
                .facets
                .includes_except(book, || self.on_device(book), skip)
    }

    /// A local-folder title or a finished download: playable without the server.
    pub(crate) fn on_device(&self, book: &Book) -> bool {
        book.source_kind == SourceKind::Local
            || self.download_status(&book.id) == super::download_manager::DownloadStatus::Downloaded
    }

    /// The values of a facet among the books the other filters leave, with how many books
    /// each has: the most common first, at most 100, the chosen value always included.
    pub fn facet_values(&self, kind: FacetKind) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, String, usize)> = Vec::new();
        let mut index = std::collections::HashMap::new();
        for book in self
            .books
            .iter()
            .filter(|book| self.book_passes(book, Some(kind)))
        {
            for value in kind.values(book) {
                let folded = fold_text(&value);
                let slot = *index.entry(folded.clone()).or_insert_with(|| {
                    counts.push((folded, value, 0));
                    counts.len() - 1
                });
                counts[slot].2 += 1;
            }
        }
        counts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let chosen = self.browse.facets.get(kind).map(fold_text);
        let mut values: Vec<(String, usize)> = counts
            .iter()
            .take(100)
            .map(|(_, value, count)| (value.clone(), *count))
            .collect();
        if let Some(chosen) = chosen
            && !counts
                .iter()
                .take(100)
                .any(|(folded, ..)| *folded == chosen)
        {
            let (value, count) = counts
                .iter()
                .find(|(folded, ..)| *folded == chosen)
                .map_or_else(
                    || {
                        (
                            self.browse.facets.get(kind).unwrap_or_default().to_owned(),
                            0,
                        )
                    },
                    |(_, value, count)| (value.clone(), *count),
                );
            values.insert(0, (value, count));
        }
        values
    }

    /// Started, unfinished books, the one listened to last first.
    pub fn continue_listening(&self) -> Vec<usize> {
        let mut indexes: Vec<usize> = (0..self.books.len())
            .filter(|&idx| {
                self.books[idx].in_progress() && !self.hidden_from_continue(&self.books[idx].id)
            })
            .collect();
        SortBy::RecentActivity.sort_indices(&self.books, &mut indexes);
        indexes
    }

    /// The `limit` newest additions to the catalog, whatever was listened to since.
    pub fn recently_added(&self, limit: usize) -> Vec<usize> {
        let mut indexes: Vec<usize> = (0..self.books.len()).collect();
        SortBy::RecentlyAdded.sort_indices(&self.books, &mut indexes);
        indexes.truncate(limit);
        indexes
    }

    pub fn books_by_ids(&self, ids: &[String]) -> Vec<usize> {
        ids.iter()
            .filter_map(|id| {
                self.book_index
                    .get(id)
                    .copied()
                    .or_else(|| self.books.iter().position(|b| &b.id == id))
            })
            .collect()
    }

    pub fn refresh_audio_routes(&mut self) {
        let Some(handle) = self.handle.clone() else {
            self.audio_routes = hobel::list_audio_output_devices();
            self.audio_routes_loading = false;
            return;
        };
        self.audio_routes_loading = true;
        background("audio-routes", async move {
            let devices = hobel::list_audio_output_devices();
            handle.update_if(move |state, _| {
                state.audio_routes = devices;
                state.audio_routes_loading = false;
                true
            });
        });
    }

    pub fn select_audio_output(&mut self, id: String, name: String, tx: &mut Tx) {
        if self.receiver.active.is_some() {
            self.disconnect_receiver(true, tx);
        }
        if let Some(handle) = self.handle.clone() {
            background("select-audio-route", async move {
                let res = hobel::select_audio_route(&id);
                let devices = hobel::list_audio_output_devices();
                handle.update_if(move |state, tx| {
                    state.audio_routes = devices;
                    match res {
                        Ok(()) => state.toast(crate::tf!("toast.audio_routed", "name" => name), tx),
                        Err(err) => state.toast(err.to_string(), tx),
                    }
                    true
                });
            });
            return;
        }
        match hobel::select_audio_route(&id) {
            Ok(()) => {
                self.audio_routes = hobel::list_audio_output_devices();
                self.toast(crate::tf!("toast.audio_routed", "name" => name), tx);
            }
            Err(err) => self.toast(err.to_string(), tx),
        }
    }

    pub fn recommended_next(&self) -> Vec<&Book> {
        let current_book = self.player.book();
        let current_id = current_book.map(|b| self.library_id(&b.id));
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(6);
        let mut push = |idx: usize| {
            if out.len() >= 6 || !seen.insert(idx) {
                return;
            }
            let b = &self.books[idx];
            if Some(b.id.as_str()) != current_id && !self.queue.contains(&b.id) && !b.finished {
                out.push(b);
            }
        };

        // 1. Next unfinished volumes in the currently loaded book's series (reading order).
        if let Some(current) = current_book {
            for entry in current.series_entries_resolved() {
                let idxs = self.series_books(&entry.name);
                let pos = idxs.iter().position(|&idx| {
                    let b = &self.books[idx];
                    Some(b.id.as_str()) == current_id
                        || (current.remote_id.is_some() && b.remote_id == current.remote_id)
                });
                match pos {
                    Some(p) => {
                        for &idx in idxs[p + 1..].iter().chain(idxs[..p].iter()) {
                            push(idx);
                        }
                    }
                    None => {
                        for idx in idxs {
                            push(idx);
                        }
                    }
                }
            }
        }

        // 2. Next unfinished volumes in other started/finished series, most recent first.
        for (_, idxs) in self.continue_series_groups() {
            if let Some(latest) = idxs
                .iter()
                .rposition(|&idx| self.books[idx].in_progress() || self.books[idx].finished)
            {
                for &idx in idxs[latest + 1..].iter().chain(idxs[..latest].iter()) {
                    push(idx);
                }
            }
        }

        // 3. Other in-progress titles.
        for idx in self.continue_listening() {
            push(idx);
        }

        // 4. Remaining unfinished titles.
        for idx in 0..self.books.len() {
            push(idx);
        }
        out
    }

    pub fn add_bookmark(&mut self, id: &str, tx: &mut Tx) {
        self.add_clip(id, None, String::new(), tx);
    }

    /// Saves a new clip at the current position of `id`. Every call creates its own clip with a
    /// unique id, so two clips in the same second both survive.
    pub fn add_clip(&mut self, id: &str, title: Option<String>, note: String, tx: &mut Tx) {
        let time = if self.is_loaded(id) {
            self.player.position()
        } else if let Some(book) = self.book(id) {
            book.position
        } else {
            return;
        };
        let title = title
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| crate::tf!("toast.clip_at", "time" => fmt_hms(time)));
        let clip_id = self.alloc_id("clip");
        self.bookmarks.push(Bookmark {
            id: clip_id.clone(),
            library_item_id: id.into(),
            title,
            time,
            note: note.trim().to_owned(),
        });
        self.last_clip_id = Some(clip_id.clone());
        self.clip_editing = None;
        self.clip_title_input = TextEdit::new("");
        self.clip_note_input = TextEdit::new("");
        self.on_clip_added(&clip_id);
        self.save_preferences();
        self.pump_bookmarks();
        if self.sheet.detent() != SheetDetent::Closed
            && matches!(self.player_panel, PlayerPanel::Main | PlayerPanel::CarMode)
        {
            self.clip_toast_until = tx.clock() + 3.5;
            tx.wake_at(self.clip_toast_until);
        } else {
            self.toast(crate::t!("toast.clip_saved"), tx);
        }
    }

    /// Changes the title and note of a saved clip. Its identity and captured position stay fixed;
    /// an empty title keeps the current one.
    pub fn update_clip(&mut self, clip_id: &str, title: Option<String>, note: String, tx: &mut Tx) {
        let Some(mark) = self.bookmarks.iter_mut().find(|mark| mark.id == clip_id) else {
            return;
        };
        if let Some(title) = title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
            mark.title = title;
        }
        mark.note = note.trim().to_owned();
        self.clip_editing = None;
        self.clip_title_input = TextEdit::new("");
        self.clip_note_input = TextEdit::new("");
        self.on_clip_updated(clip_id);
        self.save_preferences();
        self.pump_bookmarks();
        self.toast(crate::t!("toast.clip_updated"), tx);
    }

    /// Opens the clip composer filled with an existing clip.
    pub fn begin_edit_clip(&mut self, clip_id: &str) {
        let Some(mark) = self.bookmarks.iter().find(|mark| mark.id == clip_id) else {
            return;
        };
        self.clip_title_input = TextEdit::new(&mark.title);
        self.clip_note_input = TextEdit::new(&mark.note);
        self.clip_editing = Some(clip_id.to_owned());
        self.clip_toast_until = 0.0;
        self.clips_composer_open = true;
    }

    /// Opens or closes the composer for a new clip, dropping any half-edited clip.
    pub fn toggle_new_clip_composer(&mut self) {
        let reopen = !self.clips_composer_open || self.clip_editing.is_some();
        self.clip_editing = None;
        self.clip_title_input = TextEdit::new("");
        self.clip_note_input = TextEdit::new("");
        self.clips_composer_open = reopen;
    }

    /// Submits the composer: updates the clip being edited, or saves a new one for `book_id`.
    pub fn save_clip_form(&mut self, book_id: &str, tx: &mut Tx) {
        let title = self.clip_title_input.text.clone();
        let note = self.clip_note_input.text.clone();
        match self.clip_editing.clone() {
            Some(clip_id) => self.update_clip(&clip_id, Some(title), note, tx),
            None => self.add_clip(book_id, Some(title), note, tx),
        }
        self.clips_composer_open = false;
    }

    pub fn delete_clip(&mut self, clip_id: &str, tx: &mut Tx) {
        let Some(pos) = self.bookmarks.iter().position(|mark| mark.id == clip_id) else {
            return;
        };
        let removed = self.bookmarks.remove(pos);
        if self.clip_editing.as_deref() == Some(clip_id) {
            self.clip_editing = None;
            self.clips_composer_open = false;
            self.clip_title_input = TextEdit::new("");
            self.clip_note_input = TextEdit::new("");
        }
        if self.last_clip_id.as_deref() == Some(clip_id) {
            self.last_clip_id = None;
        }
        self.on_clip_deleted(&removed);
        self.save_preferences();
        self.pump_bookmarks();
        self.toast(crate::t!("toast.clip_removed"), tx);
    }

    pub fn share(&mut self, id: &str, tx: &mut Tx) {
        self.open_share_dialog(id, tx);
    }

    pub(crate) fn share_or_copy_text(&mut self, text: String, toast_msg: &str, tx: &mut Tx) {
        let changed = self.share_fallback.clone();
        let handle = self.handle.clone();
        tx.share_then(
            ShareRequest::text(&text).title(crate::t!("toast.share_title")),
            move |result| {
                if result == ShareResult::Unsupported {
                    changed.set(true);
                }
                if let ShareResult::Failed(_) = result
                    && let Some(handle) = handle
                {
                    handle.update(|s, tx| s.toast(crate::t!("toast.share_failed"), tx));
                }
            },
        );
        if self.share_fallback.take() {
            tx.copy(text);
            self.toast(toast_msg, tx);
        }
    }
}

/// How long a removal toast, and its undo, stays on screen.
const UNDO_TOAST_SECONDS: f64 = 6.0;

/// A collection whose members the user can edit.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ListTarget {
    Favorites,
    Queue,
    Custom(String),
}

impl ListTarget {
    fn of(kind: &CollectionKind) -> Option<Self> {
        match kind {
            CollectionKind::Favorites => Some(Self::Favorites),
            CollectionKind::Queue => Some(Self::Queue),
            CollectionKind::CustomList(id) => Some(Self::Custom(id.clone())),
            _ => None,
        }
    }
}

/// The last removal from a list, favourites or Up Next, kept until its toast goes away.
pub struct ListUndo {
    target: ListTarget,
    entries: Vec<(usize, String)>,
}

fn id_suffix(id: &str, prefix: &str) -> Option<u64> {
    id.strip_prefix(prefix)?.parse().ok()
}

fn assign_bookmark_id(mark: &mut Bookmark, seen: &mut HashSet<String>, counter: &mut u64) {
    if mark.id.is_empty() || !seen.insert(mark.id.clone()) {
        *counter += 1;
        mark.id = format!("clip-{counter}");
        seen.insert(mark.id.clone());
    }
}

#[cfg(test)]
#[path = "state_library_tests.rs"]
mod tests;
