use std::collections::BTreeMap;
use std::sync::Arc;

use hobel::{ShareRequest, ShareResult, TextEdit, Tx};
use hobel_kit::SheetDetent;

use super::storage::background;
use super::{ActiveDialog, PlayerPanel, State};
use crate::model::{Book, Bookmark, CustomList, ListSurface, SortBy, fmt_hms};

impl State {
    pub fn cards(&self, surface: ListSurface) -> bool {
        match surface {
            ListSurface::Books => self.grid_mode,
            ListSurface::Series => self.series_cards,
            ListSurface::Authors => self.author_cards,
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
            ListSurface::Genres => self.genre_cards = !self.genre_cards,
            ListSurface::Collection => self.collection_cards = !self.collection_cards,
            ListSurface::Search => self.search_cards = !self.search_cards,
        }
        self.save_preferences();
    }

    pub fn set_sort(&mut self, sort: SortBy) {
        self.sort_by = sort;
        self.active_dialog = None;
        self.save_preferences();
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
        self.queue.retain(|q| q != &id);
        self.queue.insert(0, id);
        self.active_dialog = None;
        self.save_preferences();
        self.toast(crate::t!("toast.added_play_next"), tx);
    }

    pub fn add_to_queue(&mut self, ids: Vec<String>, tx: &mut Tx) {
        let mut added = 0usize;
        for id in ids {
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
        self.queue.retain(|q| q != id);
        self.save_preferences();
        self.toast(crate::t!("toast.removed_up_next"), tx);
    }

    pub(super) fn pop_next_queued(&mut self) -> Option<String> {
        while !self.queue.is_empty() {
            let next = self.queue.remove(0);
            if self.book(&next).is_some() {
                self.save_preferences();
                return Some(next);
            }
        }
        None
    }

    pub fn toggle_favorite(&mut self, id: &str, tx: &mut Tx) {
        if let Some(pos) = self.favorites.iter().position(|f| f == id) {
            self.favorites.remove(pos);
            self.toast(crate::t!("toast.removed_favorites"), tx);
        } else {
            self.favorites.push(id.to_owned());
            self.toast(crate::t!("toast.added_favorites"), tx);
        }
        self.active_dialog = None;
        self.save_preferences();
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f == id)
    }

    pub fn mark_finished(&mut self, ids: Vec<String>, finished: bool, tx: &mut Tx) {
        let mut count = 0usize;
        for id in &ids {
            if let Some(book) = self.book(id) {
                let position = if finished { book.duration } else { 0.0 };
                self.sync_explicit_progress(id.clone(), position, finished);
            }
        }
        let books = Arc::make_mut(&mut self.books);
        for id in &ids {
            if let Some(book) = books.iter_mut().find(|b| b.id == *id) {
                book.finished = finished;
                book.position = if finished { book.duration } else { 0.0 };
                count += 1;
            }
            if let Some(detail) = self.detail_cache.get_mut(id) {
                detail.finished = finished;
                detail.position = if finished { detail.duration } else { 0.0 };
            }
            if let Some(copy) = self.server_copies.get_mut(id) {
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

    pub fn create_list(&mut self, tx: &mut Tx) {
        let name = self.list_name_input.text.trim().to_owned();
        if name.is_empty() {
            self.toast(crate::t!("toast.enter_list_name"), tx);
            return;
        }
        let id = format!(
            "list-{}",
            self.custom_lists.len() + 1 + name.len() * 17
        );
        self.custom_lists.push(CustomList {
            id,
            name: name.clone(),
            book_ids: Vec::new(),
        });
        self.list_name_input = TextEdit::new("");
        self.active_dialog = None;
        self.save_preferences();
        self.toast(crate::tf!("toast.created_list", "name" => name), tx);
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
        let ids: Vec<String> = self.selected_books.iter().cloned().collect();
        if !ids.is_empty() {
            self.active_dialog = Some(ActiveDialog::AddToList(ids));
        }
    }

    pub fn series_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, book) in self.books.iter().enumerate() {
            if let Some(series) = book.series_base() {
                map.entry(series.to_owned()).or_default().push(idx);
            }
        }
        map.into_iter().collect()
    }

    pub fn author_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, book) in self.books.iter().enumerate() {
            let author = book.author.trim();
            if !author.is_empty() {
                map.entry(author.to_owned()).or_default().push(idx);
            }
        }
        map.into_iter().collect()
    }

    pub fn genre_groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, book) in self.books.iter().enumerate() {
        if book.genres.is_empty() {
            map.entry(crate::t!("browse.default_genre").to_owned())
                .or_default()
                .push(idx);
        } else {
                for genre in &book.genres {
                    let g = genre.trim();
                    if !g.is_empty() {
                        map.entry(g.to_owned()).or_default().push(idx);
                    }
                }
            }
        }
        map.into_iter().collect()
    }

    pub fn filtered_sorted_books(&self) -> Vec<usize> {
        let mut indexes: Vec<usize> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| {
                let source_ok = self
                    .source_filter
                    .as_deref()
                    .is_none_or(|src| {
                        book.source_id == src
                            || self.server_copies.get(&book.id).is_some_and(|copy| copy.source_id == src)
                    });
                (source_ok && self.filter.includes(book)).then_some(idx)
            })
            .collect();
        self.sort_by.sort_indices(&self.books, &mut indexes);
        indexes
    }

    pub fn books_by_ids(&self, ids: &[String]) -> Vec<usize> {
        ids.iter()
            .filter_map(|id| self.books.iter().position(|b| &b.id == id))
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
        let current_id = self.player.book().map(|b| b.id.as_str());
        self.books
            .iter()
            .filter(|b| {
                Some(b.id.as_str()) != current_id
                    && !self.queue.contains(&b.id)
                    && !b.finished
            })
            .take(6)
            .collect()
    }

    pub fn add_bookmark(&mut self, id: &str, tx: &mut Tx) {
        self.add_clip(id, None, String::new(), tx);
    }

    pub fn add_clip(&mut self, id: &str, title: Option<String>, note: String, tx: &mut Tx) {
        let bookmark = if self.is_loaded(id) {
            let default_title = crate::tf!("toast.clip_at", "time" => fmt_hms(self.player.position()));
            let title = title
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .unwrap_or(default_title);
            self.player.add_bookmark(title, note.trim().to_owned())
        } else {
            self.book(id).map(|book| {
                let default_title = crate::tf!("toast.clip_at", "time" => fmt_hms(book.position));
                let title = title
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .unwrap_or(default_title);
                Bookmark {
                    library_item_id: id.into(),
                    title,
                    time: book.position,
                    note: note.trim().to_owned(),
                }
            })
        };
        if let Some(bookmark) = bookmark {
            if let Some(saved) = self.bookmarks.iter_mut().find(|saved| {
                saved.library_item_id == id && saved.time.floor() == bookmark.time.floor()
            }) {
                *saved = bookmark;
            } else {
                self.bookmarks.push(bookmark);
            }
            self.clip_title_input = TextEdit::new("");
            self.clip_note_input = TextEdit::new("");
            self.save_preferences();
            if self.sheet.detent() != SheetDetent::Closed && self.player_panel == PlayerPanel::Main {
                self.clip_toast_until = tx.clock() + 3.5;
                tx.wake_at(self.clip_toast_until);
            } else {
                self.toast(crate::t!("toast.clip_saved"), tx);
            }
        }
    }

    pub fn delete_clip(&mut self, id: &str, time: f64, tx: &mut Tx) {
        let before = self.bookmarks.len();
        self.bookmarks
            .retain(|b| !(b.library_item_id == id && (b.time - time).abs() < 0.5));
        if self.bookmarks.len() != before {
            self.save_preferences();
            self.toast(crate::t!("toast.clip_removed"), tx);
        }
    }

    pub fn share(&mut self, id: &str, tx: &mut Tx) {
        let Some(book) = self.book(id) else { return };
        let mut text = format!("{} — {}", book.title, book.author);
        if let Some(remote_id) = &book.remote_id
            && let Some(client) = self.client_for(&book.source_id)
        {
            text.push_str(&format!("\n{}", client.share_url(remote_id)));
        }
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
            self.toast(crate::t!("toast.book_copied"), tx);
        }
    }
}
