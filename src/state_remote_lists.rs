use std::collections::{HashMap, HashSet, VecDeque};

use hobel::{TextEdit, Tx};
use serde::{Deserialize, Serialize};

use super::State;
use super::storage::background;
#[cfg(test)]
use crate::api::admin::AdminPermissions;
use crate::api::remote_lists::{ApiRemoteList, ApiRemoteListItem, RemoteItemRef};
use crate::api::status_error;
use crate::model::{Book, Route};

pub use crate::api::remote_lists::RemoteListKind;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RemoteListItem {
    pub library_item_id: String,
    pub episode_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub duration: f64,
    pub has_cover: bool,
    pub available_on_server: bool,
}

impl RemoteListItem {
    pub fn from_api(item: ApiRemoteListItem) -> Self {
        Self {
            library_item_id: item.library_item_id,
            episode_id: item.episode_id,
            title: item.title,
            subtitle: item.subtitle,
            duration: item.duration,
            has_cover: item.has_cover,
            available_on_server: item.available_on_server,
        }
    }

    pub fn item_ref(&self) -> RemoteItemRef {
        RemoteItemRef {
            library_item_id: self.library_item_id.clone(),
            episode_id: self.episode_id.clone(),
        }
    }

    pub fn is_episode(&self) -> bool {
        self.episode_id.is_some()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RemoteList {
    pub source_id: String,
    pub id: String,
    pub library_id: String,
    pub kind: RemoteListKind,
    pub name: String,
    pub description: String,
    pub last_update: u64,
    pub items: Vec<RemoteListItem>,
}

impl RemoteList {
    pub fn from_api(source_id: &str, list: ApiRemoteList) -> Self {
        Self {
            source_id: source_id.to_owned(),
            id: list.id,
            library_id: list.library_id,
            kind: list.kind,
            name: list.name,
            description: list.description,
            last_update: list.last_update,
            items: list
                .items
                .into_iter()
                .map(RemoteListItem::from_api)
                .collect(),
        }
    }

    pub fn item_refs(&self) -> Vec<RemoteItemRef> {
        self.items.iter().map(RemoteListItem::item_ref).collect()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct RemoteListsPersisted {
    pub lists: Vec<RemoteList>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteListDialog {
    New {
        source_id: String,
        kind: RemoteListKind,
        items: Vec<RemoteItemRef>,
    },
    Rename {
        source_id: String,
        list_id: String,
    },
    ConfirmDelete {
        source_id: String,
        list_id: String,
    },
}

#[derive(Clone, Debug)]
pub struct RemoteListConflict {
    pub source_id: String,
    pub list_id: String,
    pub kind: RemoteListKind,
    pub server_list: RemoteList,
    pub intended_name: String,
    pub intended_items: Vec<RemoteItemRef>,
}

#[derive(Default)]
pub struct RemoteListsState {
    pub lists: Vec<RemoteList>,
    pub loading_sources: HashSet<String>,
    pub busy_lists: HashSet<(String, String)>,
    source_generations: HashMap<String, u64>,
    pub dialog: Option<RemoteListDialog>,
    pub name_input: TextEdit,
    pub conflict: Option<RemoteListConflict>,
    pub(crate) remote_play_queue: VecDeque<String>,
    pub(crate) remote_queue_start: Option<(String, Option<f64>)>,
}

impl RemoteListsState {
    pub(super) fn apply_persisted(&mut self, persisted: RemoteListsPersisted) {
        self.lists = persisted.lists;
    }

    pub(super) fn snapshot(&self) -> RemoteListsPersisted {
        RemoteListsPersisted {
            lists: self.lists.clone(),
        }
    }

    pub(super) fn clear_runtime(&mut self) {
        self.lists.clear();
        self.clear_ui();
        for generation in self.source_generations.values_mut() {
            *generation += 1;
        }
    }

    pub(super) fn clear_ui(&mut self) {
        self.loading_sources.clear();
        self.busy_lists.clear();
        self.dialog = None;
        self.name_input = TextEdit::new("");
        self.conflict = None;
        self.remote_play_queue.clear();
        self.remote_queue_start = None;
    }

    fn bump_source_gen(&mut self, source_id: &str) -> u64 {
        let entry = self
            .source_generations
            .entry(source_id.to_owned())
            .or_insert(0);
        *entry += 1;
        *entry
    }

    fn source_gen(&self, source_id: &str) -> u64 {
        self.source_generations.get(source_id).copied().unwrap_or(0)
    }

    pub(super) fn invalidate_source(&mut self, source_id: &str) {
        self.bump_source_gen(source_id);
        self.loading_sources.remove(source_id);
        self.busy_lists.retain(|(src, _)| src != source_id);
        if matches!(
            &self.dialog,
            Some(RemoteListDialog::New { source_id: s, .. }
                | RemoteListDialog::Rename { source_id: s, .. }
                | RemoteListDialog::ConfirmDelete { source_id: s, .. })
            if s == source_id
        ) {
            self.dialog = None;
            self.name_input = TextEdit::new("");
        }
        if self
            .conflict
            .as_ref()
            .is_some_and(|c| c.source_id == source_id)
        {
            self.conflict = None;
        }
    }
}

impl State {
    pub fn visible_remote_lists(&self) -> Vec<&RemoteList> {
        if self.demo_mode && !self.has_configured_sources() {
            return Vec::new();
        }
        let mut lists: Vec<&RemoteList> = self
            .remote_lists
            .lists
            .iter()
            .filter(|list| {
                self.server_sources
                    .iter()
                    .any(|srv| srv.enabled && srv.id == list.source_id)
            })
            .collect();
        lists.sort_by(|a, b| {
            let kind_ord =
                (a.kind != RemoteListKind::Collection).cmp(&(b.kind != RemoteListKind::Collection));
            kind_ord
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        lists
    }

    pub fn remote_list(&self, source_id: &str, list_id: &str) -> Option<&RemoteList> {
        self.remote_lists
            .lists
            .iter()
            .find(|list| list.source_id == source_id && list.id == list_id)
    }

    pub fn remote_list_title(&self, source_id: &str, list_id: &str) -> String {
        self.remote_list(source_id, list_id)
            .map(|list| list.name.clone())
            .unwrap_or_else(|| crate::t!("browse.route_custom_list").into())
    }

    pub fn remote_source_name(&self, source_id: &str) -> String {
        self.server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| source_id.to_owned())
    }

    pub fn can_manage_remote_list(&self, source_id: &str, kind: RemoteListKind) -> bool {
        match kind {
            RemoteListKind::Playlist => true,
            RemoteListKind::Collection => {
                self.admin_permissions(source_id).can_manage_collections()
            }
        }
    }

    pub fn can_edit_remote_list(&self, source_id: &str, kind: RemoteListKind) -> bool {
        self.network_status.online()
            && self.client_for(source_id).is_some()
            && self.can_manage_remote_list(source_id, kind)
    }

    pub fn can_delete_remote_list(&self, source_id: &str, kind: RemoteListKind) -> bool {
        if !self.network_status.online() || self.client_for(source_id).is_none() {
            return false;
        }
        match kind {
            RemoteListKind::Playlist => true,
            RemoteListKind::Collection => {
                self.admin_permissions(source_id).can_delete_collections()
            }
        }
    }

    pub fn remote_edit_block_reason(
        &self,
        source_id: &str,
        kind: RemoteListKind,
    ) -> Option<&'static str> {
        if !self.network_status.online() {
            Some(crate::t!("remote_lists.offline_read_only"))
        } else if self.client_for(source_id).is_none() {
            Some(crate::t!("remote_lists.sign_in_required"))
        } else if !self.can_manage_remote_list(source_id, kind) {
            Some(crate::t!("remote_lists.permission_read_only"))
        } else {
            None
        }
    }

    pub fn resolve_remote_list_item<'a>(
        &'a self,
        source_id: &str,
        item: &RemoteListItem,
    ) -> Option<&'a Book> {
        if let Some(ep_id) = item.episode_id.as_deref() {
            return self.books.iter().find(|book| {
                book.source_id == source_id
                    && book.remote_id.as_deref() == Some(item.library_item_id.as_str())
                    && book.episode_id.as_deref() == Some(ep_id)
            });
        }
        let candidate = format!("{source_id}:{}", item.library_item_id);
        let mapped = self.library_id(&candidate);
        if let Some(book) = self.book(mapped)
            && book.episode_id.is_none()
        {
            return Some(book);
        }
        self.books.iter().find(|book| {
            book.source_id == source_id
                && book.remote_id.as_deref() == Some(item.library_item_id.as_str())
                && book.episode_id.is_none()
        })
    }

    pub fn remote_list_counts(&self, list: &RemoteList) -> (usize, usize) {
        let available = list
            .items
            .iter()
            .filter(|item| {
                self.resolve_remote_list_item(&list.source_id, item)
                    .is_some()
            })
            .count();
        (available, list.items.len() - available)
    }

    pub fn remote_list_summary(&self, list: &RemoteList) -> String {
        let kind = match list.kind {
            RemoteListKind::Collection => crate::t!("remote_lists.kind_collection"),
            RemoteListKind::Playlist => crate::t!("remote_lists.kind_playlist"),
        };
        let source = self.remote_source_name(&list.source_id);
        let (available, missing) = self.remote_list_counts(list);
        let titles = crate::tp!("count.titles", available);
        if missing == 0 {
            format!("{kind} · {source} · {titles}")
        } else {
            format!(
                "{kind} · {source} · {titles} · {}",
                crate::tp!("count.unavailable", missing)
            )
        }
    }

    pub fn remote_identity_for(&self, book_id: &str, source_id: &str) -> Option<RemoteItemRef> {
        if let Some(book) = self.book(book_id)
            && book.source_id == source_id
            && let Some(remote_id) = &book.remote_id
        {
            return Some(RemoteItemRef {
                library_item_id: remote_id.clone(),
                episode_id: book.episode_id.clone(),
            });
        }
        if let Some(copy) = self.server_copies.get(book_id)
            && copy.source_id == source_id
            && let Some(remote_id) = &copy.remote_id
        {
            return Some(RemoteItemRef {
                library_item_id: remote_id.clone(),
                episode_id: copy.episode_id.clone(),
            });
        }
        None
    }

    pub fn is_remote_list_busy(&self, source_id: &str, list_id: &str) -> bool {
        self.remote_lists
            .busy_lists
            .contains(&(source_id.to_owned(), list_id.to_owned()))
    }

    pub(crate) fn retain_library_lists(&mut self, source_id: &str, library_id: &str) {
        self.remote_lists
            .lists
            .retain(|list| list.source_id != source_id || list.library_id == library_id);
    }

    pub(crate) fn remove_source_remote_lists(&mut self, source_id: &str) {
        self.remote_lists.invalidate_source(source_id);
        self.remote_lists
            .lists
            .retain(|list| list.source_id != source_id);
        let mut queue = std::mem::take(&mut self.remote_lists.remote_play_queue);
        queue.retain(|id| self.book(id).is_none_or(|book| book.source_id != source_id));
        self.remote_lists.remote_play_queue = queue;
        if matches!(
            self.nav.active_stack().current(),
            Route::RemoteList { source_id: s, .. } if s == source_id
        ) {
            self.nav.active_stack_mut().pop();
        }
    }

    pub(crate) fn apply_fetched_remote_lists(
        &mut self,
        source_id: &str,
        library_id: &str,
        fetched: Vec<RemoteList>,
    ) {
        self.remote_lists
            .lists
            .retain(|list| list.source_id != source_id);
        self.remote_lists.lists.extend(
            fetched
                .into_iter()
                .filter(|list| list.library_id == library_id),
        );
        self.save_preferences();
    }

    pub(crate) fn upsert_remote_list(&mut self, list: RemoteList) {
        if let Some(slot) = self
            .remote_lists
            .lists
            .iter_mut()
            .find(|existing| existing.source_id == list.source_id && existing.id == list.id)
        {
            *slot = list;
        } else {
            self.remote_lists.lists.push(list);
        }
        self.save_preferences();
    }

    pub(crate) fn drop_remote_list(&mut self, source_id: &str, list_id: &str) {
        self.remote_lists
            .lists
            .retain(|existing| !(existing.source_id == source_id && existing.id == list_id));
        if matches!(
            self.nav.active_stack().current(),
            Route::RemoteList { source_id: s, list_id: l } if s == source_id && l == list_id
        ) {
            self.nav.active_stack_mut().pop();
        }
        self.save_preferences();
    }

    pub fn refresh_remote_lists_for(&mut self, source_id: &str, tx: Option<&mut Tx>) {
        self.refresh_remote_lists_inner(source_id, false, tx);
    }

    pub fn refresh_remote_lists_manual(&mut self, source_id: &str, tx: &mut Tx) {
        if !self.network_status.online() {
            self.toast(crate::t!("remote_lists.offline_read_only"), tx);
            return;
        }
        if self.client_for(source_id).is_none() {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        }
        self.refresh_remote_lists_inner(source_id, true, Some(tx));
    }

    pub fn refresh_all_remote_lists(&mut self, tx: &mut Tx) {
        if !self.network_status.online() {
            self.toast(crate::t!("remote_lists.offline_read_only"), tx);
            return;
        }
        let ids: Vec<String> = self
            .server_sources
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            if self.client_for(&id).is_some() {
                self.refresh_remote_lists_inner(&id, true, None);
            }
        }
        self.toast(crate::t!("remote_lists.refreshing"), tx);
    }

    fn refresh_remote_lists_inner(
        &mut self,
        source_id: &str,
        notify_errors: bool,
        _tx: Option<&mut Tx>,
    ) {
        if !self.network_status.online() {
            return;
        }
        let Some(library_id) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id && s.enabled)
            .and_then(|s| s.library_id.clone())
        else {
            return;
        };
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            return;
        };
        let sid = source_id.to_owned();
        let generation = self.remote_lists.bump_source_gen(source_id);
        self.remote_lists.loading_sources.insert(sid.clone());

        if !background("remote-lists-refresh", async move {
            let cols = client.fetch_library_collections(&library_id).await;
            let pls = client.fetch_library_playlists(&library_id).await;
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.loading_sources.remove(&sid);
                let still_matching = state.server_sources.iter().any(|s| {
                    s.id == sid && s.enabled && s.library_id.as_deref() == Some(library_id.as_str())
                });
                if !still_matching {
                    return false;
                }
                match (cols, pls) {
                    (Ok(cols), Ok(pls)) => {
                        let mut merged = Vec::with_capacity(cols.len() + pls.len());
                        merged.extend(cols.into_iter().map(|c| RemoteList::from_api(&sid, c)));
                        merged.extend(pls.into_iter().map(|p| RemoteList::from_api(&sid, p)));
                        state.apply_fetched_remote_lists(&sid, &library_id, merged);
                    }
                    (Err(err), _) | (_, Err(err)) => {
                        if notify_errors {
                            state.toast(err.to_string(), tx);
                        }
                    }
                }
                true
            });
        }) {
            self.remote_lists.loading_sources.remove(source_id);
        }
    }

    pub fn open_new_remote_list_dialog(
        &mut self,
        source_id: String,
        kind: RemoteListKind,
        book_ids: Vec<String>,
        tx: &mut Tx,
    ) {
        if let Some(reason) = self.remote_edit_block_reason(&source_id, kind) {
            self.toast(reason, tx);
            return;
        }
        let items = self.resolve_refs_for_source(&source_id, kind, &book_ids);
        self.active_dialog = None;
        self.remote_lists.name_input = TextEdit::new("");
        self.remote_lists.dialog = Some(RemoteListDialog::New {
            source_id,
            kind,
            items,
        });
    }

    pub fn open_rename_remote_list_dialog(
        &mut self,
        source_id: String,
        list_id: String,
        tx: &mut Tx,
    ) {
        let Some(list) = self.remote_list(&source_id, &list_id).cloned() else {
            return;
        };
        if let Some(reason) = self.remote_edit_block_reason(&source_id, list.kind) {
            self.toast(reason, tx);
            return;
        }
        self.remote_lists.name_input = TextEdit::new(&list.name);
        self.remote_lists.dialog = Some(RemoteListDialog::Rename { source_id, list_id });
    }

    pub fn open_delete_remote_list_dialog(
        &mut self,
        source_id: String,
        list_id: String,
        tx: &mut Tx,
    ) {
        let Some(list) = self.remote_list(&source_id, &list_id) else {
            return;
        };
        if !self.network_status.online() {
            self.toast(crate::t!("remote_lists.offline_read_only"), tx);
            return;
        }
        if self.client_for(&source_id).is_none() {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        }
        if !self.can_delete_remote_list(&source_id, list.kind) {
            self.toast(crate::t!("remote_lists.permission_read_only"), tx);
            return;
        }
        self.remote_lists.dialog = Some(RemoteListDialog::ConfirmDelete { source_id, list_id });
    }

    fn resolve_refs_for_source(
        &self,
        source_id: &str,
        kind: RemoteListKind,
        book_ids: &[String],
    ) -> Vec<RemoteItemRef> {
        let mut refs = Vec::new();
        for id in book_ids {
            if let Some(r) = self.remote_identity_for(id, source_id) {
                if kind == RemoteListKind::Collection && r.episode_id.is_some() {
                    continue;
                }
                if !refs.contains(&r) {
                    refs.push(r);
                }
            }
        }
        refs
    }

    pub fn submit_remote_list_dialog(&mut self, tx: &mut Tx) {
        let Some(dialog) = self.remote_lists.dialog.clone() else {
            return;
        };
        match dialog {
            RemoteListDialog::New {
                source_id,
                kind,
                items,
            } => self.create_remote_list(&source_id, kind, items, tx),
            RemoteListDialog::Rename { source_id, list_id } => {
                self.rename_remote_list(&source_id, &list_id, tx)
            }
            RemoteListDialog::ConfirmDelete { source_id, list_id } => {
                self.delete_remote_list(&source_id, &list_id, tx)
            }
        }
    }

    pub fn create_remote_list(
        &mut self,
        source_id: &str,
        kind: RemoteListKind,
        items: Vec<RemoteItemRef>,
        tx: &mut Tx,
    ) {
        let name = self.remote_lists.name_input.text.trim().to_owned();
        if name.is_empty() {
            self.toast(crate::t!("toast.enter_list_name"), tx);
            return;
        }
        if let Some(reason) = self.remote_edit_block_reason(source_id, kind) {
            self.toast(reason, tx);
            return;
        }
        let Some(library_id) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id && s.enabled)
            .and_then(|s| s.library_id.clone())
        else {
            return;
        };
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = source_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let item_count = items.len();
        self.remote_lists.dialog = None;
        self.remote_lists.name_input = TextEdit::new("");
        if item_count > 0 {
            self.select_mode = false;
            self.selected_books.clear();
        }
        if !background("remote-list-create", async move {
            let res = client
                .create_remote_list(kind, &library_id, &name, &items)
                .await;
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                match res {
                    Ok(created) => {
                        let list = RemoteList::from_api(&sid, created);
                        let created_name = list.name.clone();
                        state.upsert_remote_list(list);
                        state.toast(crate::tf!("toast.created_list", "name" => created_name), tx);
                    }
                    Err(err) => {
                        let msg = if err == status_error(403) {
                            crate::t!("remote_lists.permission_read_only").to_owned()
                        } else {
                            err.to_string()
                        };
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn rename_remote_list(&mut self, source_id: &str, list_id: &str, tx: &mut Tx) {
        let name = self.remote_lists.name_input.text.trim().to_owned();
        if name.is_empty() {
            self.toast(crate::t!("toast.enter_list_name"), tx);
            return;
        }
        let Some(existing) = self.remote_list(source_id, list_id).cloned() else {
            self.remote_lists.dialog = None;
            return;
        };
        if let Some(reason) = self.remote_edit_block_reason(source_id, existing.kind) {
            self.toast(reason, tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = source_id.to_owned();
        let lid = list_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        self.remote_lists.dialog = None;
        self.remote_lists.name_input = TextEdit::new("");

        let expected_update = existing.last_update;
        let expected_name = existing.name.clone();
        let expected_items = existing.item_refs();
        let kind = existing.kind;

        if !background("remote-list-rename", async move {
            let outcome = checked_remote_list_update(
                &client,
                UpdateIntent {
                    source_id: sid.clone(),
                    list_id: lid.clone(),
                    kind,
                    expected_update,
                    expected_name,
                    expected_items,
                    new_name: Some(name),
                    new_items: None,
                },
            )
            .await;
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                state.apply_remote_list_mutation(
                    &sid,
                    &lid,
                    outcome,
                    tx,
                    Some(&|l| crate::tf!("toast.renamed_list", "name" => l.name)),
                );
                true
            });
        }) {
            self.remote_lists
                .busy_lists
                .remove(&(source_id.to_owned(), list_id.to_owned()));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn move_remote_list_item(
        &mut self,
        source_id: &str,
        list_id: &str,
        from_idx: usize,
        to_idx: usize,
        tx: &mut Tx,
    ) {
        let Some(existing) = self.remote_list(source_id, list_id).cloned() else {
            return;
        };
        if from_idx == to_idx || from_idx >= existing.items.len() || to_idx >= existing.items.len()
        {
            return;
        }
        if let Some(reason) = self.remote_edit_block_reason(source_id, existing.kind) {
            self.toast(reason, tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };

        let expected_update = existing.last_update;
        let expected_name = existing.name.clone();
        let expected_items = existing.item_refs();
        let mut reordered_items = expected_items.clone();
        let moved = reordered_items.remove(from_idx);
        reordered_items.insert(to_idx, moved);

        let sid = source_id.to_owned();
        let lid = list_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        let kind = existing.kind;

        if !background("remote-list-reorder", async move {
            let outcome = checked_remote_list_update(
                &client,
                UpdateIntent {
                    source_id: sid.clone(),
                    list_id: lid.clone(),
                    kind,
                    expected_update,
                    expected_name,
                    expected_items,
                    new_name: None,
                    new_items: Some(reordered_items),
                },
            )
            .await;
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                state.apply_remote_list_mutation(
                    &sid,
                    &lid,
                    outcome,
                    tx,
                    Some(&|_| crate::t!("remote_lists.order_saved").to_owned()),
                );
                true
            });
        }) {
            self.remote_lists
                .busy_lists
                .remove(&(source_id.to_owned(), list_id.to_owned()));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn add_books_to_remote_list(
        &mut self,
        source_id: &str,
        list_id: &str,
        book_ids: Vec<String>,
        tx: &mut Tx,
    ) {
        let Some(existing) = self.remote_list(source_id, list_id).cloned() else {
            return;
        };
        if let Some(reason) = self.remote_edit_block_reason(source_id, existing.kind) {
            self.toast(reason, tx);
            return;
        }
        let existing_refs = existing.item_refs();
        let candidates = self.resolve_refs_for_source(source_id, existing.kind, &book_ids);
        let to_add: Vec<RemoteItemRef> = candidates
            .into_iter()
            .filter(|item| !existing_refs.contains(item))
            .collect();
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        if to_add.is_empty() {
            self.toast(crate::t!("remote_lists.nothing_new_to_add"), tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = source_id.to_owned();
        let lid = list_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        let kind = existing.kind;

        if !background("remote-list-add", async move {
            let outcome = client
                .batch_add_remote_list_items(kind, &lid, &to_add)
                .await
                .map(|api| RemoteList::from_api(&sid, api))
                .map_err(MutationFailure::Api);
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                state.apply_remote_list_mutation(
                    &sid,
                    &lid,
                    outcome,
                    tx,
                    Some(&|l| crate::tf!("toast.added_to_list", "name" => l.name)),
                );
                true
            });
        }) {
            self.remote_lists
                .busy_lists
                .remove(&(source_id.to_owned(), list_id.to_owned()));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn remove_item_from_remote_list(
        &mut self,
        source_id: &str,
        list_id: &str,
        item: RemoteItemRef,
        tx: &mut Tx,
    ) {
        let Some(existing) = self.remote_list(source_id, list_id).cloned() else {
            return;
        };
        if let Some(reason) = self.remote_edit_block_reason(source_id, existing.kind) {
            self.toast(reason, tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = source_id.to_owned();
        let lid = list_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        let kind = existing.kind;

        if !background("remote-list-remove", async move {
            let outcome = client
                .batch_remove_remote_list_items(kind, &lid, &[item])
                .await
                .map(|api| RemoteList::from_api(&sid, api))
                .map_err(MutationFailure::Api);
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                state.apply_remote_list_mutation(
                    &sid,
                    &lid,
                    outcome,
                    tx,
                    Some(&|l| crate::tf!("toast.removed_from_list", "name" => l.name)),
                );
                true
            });
        }) {
            self.remote_lists
                .busy_lists
                .remove(&(source_id.to_owned(), list_id.to_owned()));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn delete_remote_list(&mut self, source_id: &str, list_id: &str, tx: &mut Tx) {
        let Some(existing) = self.remote_list(source_id, list_id).cloned() else {
            self.remote_lists.dialog = None;
            return;
        };
        if !self.can_delete_remote_list(source_id, existing.kind) {
            self.remote_lists.dialog = None;
            let msg = if !self.network_status.online() {
                crate::t!("remote_lists.offline_read_only")
            } else if self.client_for(source_id).is_none() {
                crate::t!("remote_lists.sign_in_required")
            } else {
                crate::t!("remote_lists.permission_read_only")
            };
            self.toast(msg, tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = source_id.to_owned();
        let lid = list_id.to_owned();
        let generation = self.remote_lists.source_gen(source_id);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        self.remote_lists.dialog = None;
        let kind = existing.kind;

        if !background("remote-list-delete", async move {
            let res = client.delete_remote_list(kind, &lid).await;
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                match res {
                    Ok(()) => {
                        state.drop_remote_list(&sid, &lid);
                        state.toast(crate::t!("toast.list_deleted"), tx);
                    }
                    Err(err) if err == status_error(404) => {
                        state.drop_remote_list(&sid, &lid);
                        state.toast(crate::t!("remote_lists.deleted_on_server"), tx);
                    }
                    Err(err) => {
                        let msg = if err == status_error(403) {
                            crate::t!("remote_lists.permission_read_only").to_owned()
                        } else {
                            err.to_string()
                        };
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.remote_lists
                .busy_lists
                .remove(&(source_id.to_owned(), list_id.to_owned()));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    pub fn resolve_remote_list_conflict_use_server(&mut self, tx: &mut Tx) {
        self.remote_lists.conflict = None;
        self.toast(crate::t!("remote_lists.conflict_kept_server"), tx);
    }

    pub fn resolve_remote_list_conflict_apply_mine(&mut self, tx: &mut Tx) {
        let Some(conflict) = self.remote_lists.conflict.take() else {
            return;
        };
        if let Some(reason) = self.remote_edit_block_reason(&conflict.source_id, conflict.kind) {
            self.toast(reason, tx);
            return;
        }
        let (Some(client), Some(handle)) =
            (self.client_for(&conflict.source_id), self.handle.clone())
        else {
            self.toast(crate::t!("remote_lists.sign_in_required"), tx);
            return;
        };
        let sid = conflict.source_id;
        let lid = conflict.list_id;
        let generation = self.remote_lists.source_gen(&sid);
        let busy_key = (sid.clone(), lid.clone());
        self.remote_lists.busy_lists.insert(busy_key.clone());
        let sid_task = sid.clone();
        let lid_task = lid.clone();

        if !background("remote-list-resolve-conflict", async move {
            let outcome = client
                .update_remote_list(
                    conflict.kind,
                    &lid_task,
                    &conflict.intended_name,
                    &conflict.intended_items,
                )
                .await
                .map(|api| RemoteList::from_api(&sid_task, api))
                .map_err(MutationFailure::Api);
            handle.update_if(move |state, tx| {
                if state.remote_lists.source_gen(&sid_task) != generation {
                    return false;
                }
                state.remote_lists.busy_lists.remove(&busy_key);
                state.apply_remote_list_mutation(
                    &sid_task,
                    &lid_task,
                    outcome,
                    tx,
                    Some(&|_| crate::t!("remote_lists.conflict_applied_mine").to_owned()),
                );
                true
            });
        }) {
            self.remote_lists.busy_lists.remove(&(sid, lid));
            self.toast(crate::t!("toast.sync_start_error"), tx);
        }
    }

    fn apply_remote_list_mutation(
        &mut self,
        source_id: &str,
        list_id: &str,
        outcome: Result<RemoteList, MutationFailure>,
        tx: &mut Tx,
        ok_message: Option<&dyn Fn(&RemoteList) -> String>,
    ) {
        match outcome {
            Ok(updated) => {
                let msg = ok_message.map(|f| f(&updated));
                self.upsert_remote_list(updated);
                if let Some(msg) = msg {
                    self.toast(msg, tx);
                }
            }
            Err(MutationFailure::Conflict(conflict)) => {
                self.upsert_remote_list(conflict.server_list.clone());
                self.remote_lists.conflict = Some(*conflict);
                self.toast(crate::t!("remote_lists.conflict_detected"), tx);
            }
            Err(MutationFailure::Api(err)) if err == status_error(404) => {
                self.drop_remote_list(source_id, list_id);
                self.toast(crate::t!("remote_lists.deleted_on_server"), tx);
            }
            Err(MutationFailure::Api(err)) => {
                let msg = if err == status_error(403) {
                    crate::t!("remote_lists.permission_read_only").to_owned()
                } else {
                    err.to_string()
                };
                self.toast(msg, tx);
            }
        }
    }

    pub fn play_remote_list(
        &mut self,
        source_id: &str,
        list_id: &str,
        start_index: usize,
        tx: &mut Tx,
    ) {
        let Some(list) = self.remote_list(source_id, list_id).cloned() else {
            return;
        };
        let playable_ids: Vec<String> = list
            .items
            .iter()
            .skip(start_index)
            .filter_map(|item| {
                self.resolve_remote_list_item(source_id, item)
                    .filter(|book| !book.ebook_only)
                    .map(|book| book.id.clone())
            })
            .collect();
        let Some((first_id, rest)) = playable_ids.split_first() else {
            self.toast(crate::t!("remote_lists.nothing_playable"), tx);
            return;
        };
        self.remote_lists.remote_play_queue = rest.iter().cloned().collect();
        self.remote_lists.remote_queue_start = None;
        self.play_book_for_remote_list(first_id, None, tx);
    }

    pub(crate) fn next_remote_queued_id(&self) -> Option<String> {
        self.remote_lists
            .remote_play_queue
            .iter()
            .find(|id| self.book(id).is_some_and(|b| !b.ebook_only))
            .cloned()
    }

    pub(crate) fn play_remote_queued(&mut self, id: &str, tx: &mut Tx) {
        self.cancel_play_request();
        let deadline = self.player.clock_deadline();
        self.remote_lists.remote_queue_start = Some((id.to_owned(), deadline));
        if !self.check_before_play(id, None) {
            self.play_checked(id, None, tx);
        }
    }

    pub(crate) fn commit_remote_queue_start(&mut self) {
        let Some((id, _)) = &self.remote_lists.remote_queue_start else {
            return;
        };
        if self.is_loaded(id) && self.player.audio_started() {
            let started = id.clone();
            if let Some(pos) = self
                .remote_lists
                .remote_play_queue
                .iter()
                .position(|entry| entry == &started)
            {
                self.remote_lists.remote_play_queue.remove(pos);
            }
            self.remote_lists.remote_queue_start = None;
        }
    }

    pub(crate) fn remote_queue_expired(&mut self, now: f64) -> bool {
        if self
            .remote_lists
            .remote_queue_start
            .as_ref()
            .is_some_and(|(_, due)| due.is_some_and(|end| now >= end))
        {
            self.cancel_play_request();
            self.remote_lists.remote_play_queue.clear();
            self.player
                .set_sleep_timer(crate::model::SleepTimer::Off, now);
            return true;
        }
        false
    }
}

enum MutationFailure {
    Conflict(Box<RemoteListConflict>),
    Api(crate::api::Error),
}

struct UpdateIntent {
    source_id: String,
    list_id: String,
    kind: RemoteListKind,
    expected_update: u64,
    expected_name: String,
    expected_items: Vec<RemoteItemRef>,
    new_name: Option<String>,
    new_items: Option<Vec<RemoteItemRef>>,
}

async fn checked_remote_list_update(
    client: &crate::api::Client,
    intent: UpdateIntent,
) -> Result<RemoteList, MutationFailure> {
    let latest = client
        .fetch_remote_list(intent.kind, &intent.list_id)
        .await
        .map_err(MutationFailure::Api)?;
    let latest_list = RemoteList::from_api(&intent.source_id, latest);
    let changed = latest_list.last_update != intent.expected_update
        || latest_list.name != intent.expected_name
        || latest_list.item_refs() != intent.expected_items;
    let target_name = intent.new_name.unwrap_or_else(|| latest_list.name.clone());
    let target_items = intent.new_items.unwrap_or_else(|| latest_list.item_refs());
    if changed {
        return Err(MutationFailure::Conflict(Box::new(RemoteListConflict {
            source_id: intent.source_id,
            list_id: intent.list_id,
            kind: intent.kind,
            server_list: latest_list,
            intended_name: target_name,
            intended_items: target_items,
        })));
    }
    client
        .update_remote_list(intent.kind, &intent.list_id, &target_name, &target_items)
        .await
        .map(|api| RemoteList::from_api(&intent.source_id, api))
        .map_err(MutationFailure::Api)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hobel::connectivity::NetworkStatus;
    use hobel::test::TestApp;

    use super::*;
    use crate::model::{AuthSession, Book, CustomList, demo_books};
    use crate::sources::{ServerSourceConfig, tag_server_book};
    use crate::spec;

    fn server_source(id: &str, name: &str, lib_id: &str) -> ServerSourceConfig {
        ServerSourceConfig {
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            media_type: "book".into(),
            id: id.into(),
            name: name.into(),
            server: "http://127.0.0.1:1".into(),
            username: "qa".into(),
            library_id: Some(lib_id.into()),
            library_name: Some("QA Library".into()),
            enabled: true,
        }
    }

    fn server_book(
        source_id: &str,
        remote_id: &str,
        episode_id: Option<&str>,
        title: &str,
    ) -> Book {
        let mut book = demo_books().remove(0);
        book.id = remote_id.into();
        book.remote_id = Some(remote_id.into());
        book.episode_id = episode_id.map(str::to_owned);
        book.title = title.into();
        tag_server_book(book, source_id, "QA Server")
    }

    fn online_state() -> State {
        let mut s = State::default();
        s.demo_scene = true;
        s.onboarding.open = false;
        s.network_status = NetworkStatus {
            online: true,
            ..NetworkStatus::unknown()
        };
        s.server_sources
            .push(server_source("srv-1", "QA Server", "lib-1"));
        s.server_sessions.insert(
            "srv-1".into(),
            AuthSession {
                refresh_token: None,
                is_admin: false,
                server: "http://127.0.0.1:1".into(),
                username: "qa".into(),
                token: "tok".into(),
            },
        );
        s
    }

    #[test]
    fn local_and_remote_namesakes_keep_separate_identities_and_survive_persistence() {
        let mut s = online_state();
        let b1 = server_book("srv-1", "item-1", None, "Book One");
        let b2 = server_book("srv-1", "item-2", None, "Book Two");
        s.books = Arc::new(vec![b1.clone(), b2.clone()]);
        s.rebuild_book_index();

        s.custom_lists.push(CustomList {
            id: "list-1".into(),
            name: "Weekend".into(),
            book_ids: vec![b1.id.clone()],
        });
        s.remote_lists.lists.push(RemoteList {
            source_id: "srv-1".into(),
            id: "rem-pl-1".into(),
            library_id: "lib-1".into(),
            kind: RemoteListKind::Playlist,
            name: "Weekend".into(),
            description: String::new(),
            last_update: 42,
            items: vec![
                RemoteListItem {
                    library_item_id: "item-2".into(),
                    title: "Book Two".into(),
                    available_on_server: true,
                    ..RemoteListItem::default()
                },
                RemoteListItem {
                    library_item_id: "item-1".into(),
                    title: "Book One".into(),
                    available_on_server: true,
                    ..RemoteListItem::default()
                },
            ],
        });
        s.set_server_permissions(
            "srv-1",
            AdminPermissions {
                user_type: "user".into(),
                ..Default::default()
            },
        );

        let saved = s.snapshot_settings();
        let mut restored = State::default();
        restored.apply_storage(super::super::storage::Storage::default(), saved);
        restored.books = Arc::new(vec![b1.clone(), b2.clone()]);
        restored.rebuild_book_index();

        assert_eq!(restored.custom_lists.len(), 1);
        assert_eq!(restored.custom_lists[0].book_ids, vec![b1.id.clone()]);
        let rem = restored.remote_list("srv-1", "rem-pl-1").unwrap();
        assert_eq!(rem.name, "Weekend");
        assert_eq!(rem.last_update, 42);
        assert_eq!(
            rem.items
                .iter()
                .map(|i| i.library_item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["item-2", "item-1"]
        );

        restored.drop_remote_list("srv-1", "rem-pl-1");
        assert!(restored.remote_list("srv-1", "rem-pl-1").is_none());
        assert_eq!(restored.custom_lists[0].name, "Weekend");
        assert_eq!(restored.custom_lists[0].book_ids, vec![b1.id]);
    }

    #[test]
    fn permissions_and_offline_mode_guard_edits_while_allowing_offline_readback() {
        let mut s = online_state();
        s.set_server_permissions(
            "srv-1",
            AdminPermissions {
                user_type: "user".into(),
                ..Default::default()
            },
        );
        s.remote_lists.lists.push(RemoteList {
            source_id: "srv-1".into(),
            id: "col-1".into(),
            library_id: "lib-1".into(),
            kind: RemoteListKind::Collection,
            name: "Shared".into(),
            description: String::new(),
            last_update: 10,
            items: vec![RemoteListItem {
                library_item_id: "missing-book".into(),
                title: "Gone Book".into(),
                ..RemoteListItem::default()
            }],
        });
        assert!(!s.can_edit_remote_list("srv-1", RemoteListKind::Collection));
        assert!(!s.can_delete_remote_list("srv-1", RemoteListKind::Collection));
        assert!(s.can_edit_remote_list("srv-1", RemoteListKind::Playlist));
        assert!(
            s.remote_edit_block_reason("srv-1", RemoteListKind::Collection)
                .is_some()
        );

        s.network_status = NetworkStatus {
            online: false,
            ..NetworkStatus::unknown()
        };
        assert!(!s.can_edit_remote_list("srv-1", RemoteListKind::Playlist));
        assert!(!s.can_delete_remote_list("srv-1", RemoteListKind::Playlist));
        assert_eq!(s.visible_remote_lists().len(), 1);

        let mut app = TestApp::phone(s, spec().view);
        app.runtime_mut().update(|s, _| {
            s.open_route(Route::RemoteList {
                source_id: "srv-1".into(),
                list_id: "col-1".into(),
            });
        });
        app.settle();
        app.key("remote-list-view");
        app.key("remote-list-block-notice");
        app.key("remote-item-unavailable-0");
    }

    #[test]
    fn mixed_books_and_episodes_resolve_unavailable_rows_and_preserve_local_queue() {
        let mut s = online_state();
        let b1 = server_book("srv-1", "book-1", None, "Alpha Book");
        let ep1 = server_book("srv-1", "pod-1", Some("ep-1"), "Episode One");
        let b2 = server_book("srv-1", "book-2", None, "Beta Book");
        s.books = Arc::new(vec![b1.clone(), ep1.clone(), b2.clone()]);
        s.rebuild_book_index();
        s.queue = vec![b2.id.clone()];

        s.remote_lists.lists.push(RemoteList {
            source_id: "srv-1".into(),
            id: "pl-mix".into(),
            library_id: "lib-1".into(),
            kind: RemoteListKind::Playlist,
            name: "Mix".into(),
            description: String::new(),
            last_update: 1,
            items: vec![
                RemoteListItem {
                    library_item_id: "book-1".into(),
                    title: "Alpha Book".into(),
                    ..RemoteListItem::default()
                },
                RemoteListItem {
                    library_item_id: "pod-1".into(),
                    episode_id: Some("ep-1".into()),
                    title: "Episode One".into(),
                    ..RemoteListItem::default()
                },
                RemoteListItem {
                    library_item_id: "pod-1".into(),
                    episode_id: Some("ep-missing".into()),
                    title: "Removed Episode".into(),
                    ..RemoteListItem::default()
                },
                RemoteListItem {
                    library_item_id: "book-2".into(),
                    title: "Beta Book".into(),
                    ..RemoteListItem::default()
                },
            ],
        });

        let list = s.remote_list("srv-1", "pl-mix").unwrap().clone();
        assert_eq!(s.remote_list_counts(&list), (3, 1));
        assert_eq!(
            s.resolve_remote_list_item("srv-1", &list.items[0])
                .map(|b| b.id.as_str()),
            Some(b1.id.as_str())
        );
        assert_eq!(
            s.resolve_remote_list_item("srv-1", &list.items[1])
                .map(|b| b.id.as_str()),
            Some(ep1.id.as_str())
        );
        assert!(
            s.resolve_remote_list_item("srv-1", &list.items[2])
                .is_none()
        );
        assert_eq!(
            s.resolve_remote_list_item("srv-1", &list.items[3])
                .map(|b| b.id.as_str()),
            Some(b2.id.as_str())
        );

        // Collections filter out episodes; playlists keep them.
        assert_eq!(
            s.resolve_refs_for_source(
                "srv-1",
                RemoteListKind::Collection,
                &[b1.id.clone(), ep1.id.clone()]
            ),
            vec![RemoteItemRef::book("book-1")]
        );
        assert_eq!(
            s.resolve_refs_for_source(
                "srv-1",
                RemoteListKind::Playlist,
                &[b1.id.clone(), ep1.id.clone()]
            ),
            vec![
                RemoteItemRef::book("book-1"),
                RemoteItemRef::episode("pod-1", "ep-1")
            ]
        );

        let mut app = TestApp::phone(s, spec().view);
        app.runtime_mut().update(|s, tx| {
            s.play_remote_list("srv-1", "pl-mix", 0, tx);
        });
        assert_eq!(
            app.state().queue,
            vec![b2.id.clone()],
            "local Up Next untouched"
        );
        assert_eq!(
            app.state()
                .remote_lists
                .remote_play_queue
                .iter()
                .cloned()
                .collect::<Vec<_>>(),
            vec![ep1.id, b2.id]
        );
    }

    #[test]
    fn live_abs_collections_playlists_permissions_and_conflict_recovery() {
        let Ok(server) = std::env::var("OPENAUDIBLE_TEST_SERVER") else {
            return;
        };
        let root_user = std::env::var("OA_QA_ROOT_USERNAME").expect("OA_QA_ROOT_USERNAME");
        let root_pass = std::env::var("OA_QA_ROOT_PASSWORD").expect("OA_QA_ROOT_PASSWORD");
        let user_a = std::env::var("OPENAUDIBLE_TEST_USERNAME").expect("OPENAUDIBLE_TEST_USERNAME");
        let pass_a = std::env::var("OPENAUDIBLE_TEST_PASSWORD").expect("OPENAUDIBLE_TEST_PASSWORD");
        let user_ro = std::env::var("OA_QA_READONLY_USERNAME").expect("OA_QA_READONLY_USERNAME");
        let pass_ro = std::env::var("OA_QA_READONLY_PASSWORD").expect("OA_QA_READONLY_PASSWORD");

        pollster::block_on(async move {
            let root_acct = crate::api::Client::new(&server)
                .unwrap()
                .login(&root_user, &root_pass)
                .await
                .unwrap();
            assert!(root_acct.permissions.can_manage_collections());
            assert!(root_acct.permissions.can_delete_collections());
            let root_client = crate::api::Client::authorized(&root_acct.session).unwrap();

            let a_acct = crate::api::Client::new(&server)
                .unwrap()
                .login(&user_a, &pass_a)
                .await
                .unwrap();
            assert!(!a_acct.permissions.can_manage_collections());
            let a_client = crate::api::Client::authorized(&a_acct.session).unwrap();

            let ro_acct = crate::api::Client::new(&server)
                .unwrap()
                .login(&user_ro, &pass_ro)
                .await
                .unwrap();
            assert!(!ro_acct.permissions.can_manage_collections());
            assert!(!ro_acct.permissions.can_delete_collections());
            assert!(!ro_acct.permissions.can_download());
            let ro_client = crate::api::Client::authorized(&ro_acct.session).unwrap();

            let libs = root_client.fetch_libraries().await.unwrap();
            let wanted = std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY").ok();
            let lib = libs
                .into_iter()
                .find(|l| {
                    l.media_type == "book" && wanted.as_ref().is_none_or(|name| &l.name == name)
                })
                .unwrap();
            let books = root_client.fetch_library_items(&lib.id).await.unwrap();
            assert!(books.len() >= 3);
            let id0 = books[0].remote_id.clone().unwrap();
            let id1 = books[1].remote_id.clone().unwrap();
            let id2 = books[2].remote_id.clone().unwrap();

            // Root creates a collection; qa-ro can read it but gets 403 on edit/create/delete.
            let col = root_client
                .create_remote_list(
                    RemoteListKind::Collection,
                    &lib.id,
                    "QA Shared Namesake",
                    &[RemoteItemRef::book(&id0), RemoteItemRef::book(&id1)],
                )
                .await
                .unwrap();
            let ro_cols = ro_client.fetch_library_collections(&lib.id).await.unwrap();
            assert!(ro_cols.iter().any(|c| c.id == col.id));
            assert_eq!(
                ro_client
                    .create_remote_list(RemoteListKind::Collection, &lib.id, "Forbidden", &[])
                    .await
                    .unwrap_err(),
                crate::api::status_error(403)
            );
            assert_eq!(
                ro_client
                    .update_remote_list(
                        RemoteListKind::Collection,
                        &col.id,
                        "Mutated",
                        &[RemoteItemRef::book(&id1)],
                    )
                    .await
                    .unwrap_err(),
                crate::api::status_error(403)
            );
            root_client
                .delete_remote_list(RemoteListKind::Collection, &col.id)
                .await
                .unwrap();

            // qa-a creates a playlist, adds an item, reorders, and verifies server readback.
            let pl = a_client
                .create_remote_list(
                    RemoteListKind::Playlist,
                    &lib.id,
                    "QA Ordered Playlist",
                    &[RemoteItemRef::book(&id0), RemoteItemRef::book(&id1)],
                )
                .await
                .unwrap();
            let pl = a_client
                .batch_add_remote_list_items(
                    RemoteListKind::Playlist,
                    &pl.id,
                    &[RemoteItemRef::book(&id2)],
                )
                .await
                .unwrap();
            assert_eq!(pl.items.len(), 3);
            let reordered = vec![
                RemoteItemRef::book(&id2),
                RemoteItemRef::book(&id0),
                RemoteItemRef::book(&id1),
            ];
            let pl2 = a_client
                .update_remote_list(
                    RemoteListKind::Playlist,
                    &pl.id,
                    "QA Ordered Playlist",
                    &reordered,
                )
                .await
                .unwrap();
            assert!(pl2.last_update >= pl.last_update);

            let readback = a_client.fetch_library_playlists(&lib.id).await.unwrap();
            let found = readback.iter().find(|p| p.id == pl.id).unwrap();
            let got_ids: Vec<&str> = found
                .items
                .iter()
                .map(|i| i.library_item_id.as_str())
                .collect();
            assert_eq!(got_ids, vec![id2.as_str(), id0.as_str(), id1.as_str()]);

            let pl3 = a_client
                .batch_remove_remote_list_items(
                    RemoteListKind::Playlist,
                    &pl.id,
                    &[RemoteItemRef::book(&id0)],
                )
                .await
                .unwrap();
            assert_eq!(pl3.items.len(), 2);

            a_client
                .delete_remote_list(RemoteListKind::Playlist, &pl.id)
                .await
                .unwrap();
            let after_del = a_client.fetch_library_playlists(&lib.id).await.unwrap();
            assert!(!after_del.iter().any(|p| p.id == pl.id));
        });
    }

    #[test]
    fn live_state_ui_crud_conflict_recovery_and_offline_readback() {
        let Ok(server) = std::env::var("OPENAUDIBLE_TEST_SERVER") else {
            return;
        };
        let user_a = std::env::var("OPENAUDIBLE_TEST_USERNAME").expect("OPENAUDIBLE_TEST_USERNAME");
        let pass_a = std::env::var("OPENAUDIBLE_TEST_PASSWORD").expect("OPENAUDIBLE_TEST_PASSWORD");
        let user_ro = std::env::var("OA_QA_READONLY_USERNAME").expect("OA_QA_READONLY_USERNAME");
        let pass_ro = std::env::var("OA_QA_READONLY_PASSWORD").expect("OA_QA_READONLY_PASSWORD");

        let (a_acct, lib, books) = pollster::block_on(async {
            let acct = crate::api::Client::new(&server)
                .unwrap()
                .login(&user_a, &pass_a)
                .await
                .unwrap();
            let client = crate::api::Client::authorized(&acct.session).unwrap();
            let lib = client
                .fetch_libraries()
                .await
                .unwrap()
                .into_iter()
                .find(|l| l.media_type == "book")
                .unwrap();
            let books = client.fetch_library_items(&lib.id).await.unwrap();
            (acct, lib, books)
        });
        assert!(books.len() >= 2);

        let mut state = State::default();
        state.demo_scene = true;
        state.attach_prefs_for_test(hobel::prefs::Prefs::memory());
        state.onboarding.open = false;
        let external_session = a_acct.session.clone();
        let lib_id = lib.id.clone();
        let source_id = state.add_server_source_from_catalog("QA Live".into(), a_acct, lib, books);
        let b0 = state.books[0].id.clone();
        let r0 = state.books[0].remote_id.clone().unwrap();
        let r1 = state.books[1].remote_id.clone().unwrap();

        // Local list with matching name must never be touched by remote operations.
        state.custom_lists.push(CustomList {
            id: "list-1".into(),
            name: "Namesake".into(),
            book_ids: vec![b0.clone()],
        });

        let mut app = TestApp::from_app(hobel::App::new(spec()).init(|| state));
        app.settle();
        app.runtime_mut().update(|s, _| {
            s.network_status = NetworkStatus {
                online: true,
                ..NetworkStatus::unknown()
            };
        });

        let client = crate::api::Client::authorized(&external_session).unwrap();
        let created = pollster::block_on(client.create_remote_list(
            RemoteListKind::Playlist,
            &lib_id,
            "Namesake",
            &[RemoteItemRef::book(&r0), RemoteItemRef::book(&r1)],
        ))
        .unwrap();
        let remote_id = created.id.clone();
        let expected_update = created.last_update;
        let sid = source_id.clone();
        app.runtime_mut().update(move |s, _| {
            s.upsert_remote_list(RemoteList::from_api(&sid, created));
        });

        // Open Library -> Lists, verify both local & remote cards render, then open remote detail.
        app.runtime_mut().update(|s, _| {
            s.select_tab(crate::model::AppTab::Library);
            s.library_subtab = crate::model::LibrarySubTab::Lists;
        });
        app.settle();
        app.key("custom-list-list-1");
        let remote_card_key = format!("remote-list-{source_id}-{remote_id}");
        let [lx, ly, lw, lh] = app.key("library-lists").rect;
        for _ in 0..20 {
            let [_, top, _, h] = app.key(&remote_card_key).rect;
            if top + h <= 780.0 {
                break;
            }
            app.runtime_mut()
                .wheel(lx + lw / 2.0, ly + lh / 2.0, -120.0);
            app.advance(0.4);
        }
        app.tap_key(&remote_card_key);
        app.settle();
        app.key("remote-list-view");
        app.key("remote-item-0");
        app.key("remote-item-1");

        // Another client reorders on the server behind State's back -> lastUpdate advances.
        pollster::block_on(async {
            std::thread::sleep(std::time::Duration::from_millis(20));
            client
                .update_remote_list(
                    RemoteListKind::Playlist,
                    &remote_id,
                    "Namesake",
                    &[RemoteItemRef::book(&r1), RemoteItemRef::book(&r0)],
                )
                .await
                .unwrap();
        });

        // Stale reorder hits checked_remote_list_update -> conflict recovery dialog opens!
        let outcome = pollster::block_on(checked_remote_list_update(
            &client,
            UpdateIntent {
                source_id: source_id.clone(),
                list_id: remote_id.clone(),
                kind: RemoteListKind::Playlist,
                expected_update,
                expected_name: "Namesake".into(),
                expected_items: vec![RemoteItemRef::book(&r0), RemoteItemRef::book(&r1)],
                new_name: None,
                new_items: Some(vec![RemoteItemRef::book(&r1), RemoteItemRef::book(&r0)]),
            },
        ));
        let sid = source_id.clone();
        let rid = remote_id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.apply_remote_list_mutation(&sid, &rid, outcome, tx, None);
        });
        app.settle();
        app.key("remote-list-conflict-dialog-dialog");
        assert_eq!(
            app.state()
                .remote_list(&source_id, &remote_id)
                .unwrap()
                .items
                .iter()
                .map(|i| i.library_item_id.as_str())
                .collect::<Vec<_>>(),
            vec![r1.as_str(), r0.as_str()],
            "conflict reloaded the server's latest order"
        );
        app.tap_key("remote-conflict-use-server");
        app.settle();
        assert!(app.state().remote_lists.conflict.is_none());
        assert_eq!(
            app.state().custom_lists[0].book_ids,
            vec![b0],
            "local namesake list was never mutated"
        );

        // Offline readback: remote list stays visible and read-only notice renders.
        app.runtime_mut().update(|s, _| {
            s.network_status = NetworkStatus {
                online: false,
                ..NetworkStatus::unknown()
            };
        });
        app.settle();
        app.key("remote-list-view");
        app.key("remote-list-block-notice");

        // Delete the test playlist from server and state.
        pollster::block_on(client.delete_remote_list(RemoteListKind::Playlist, &remote_id))
            .unwrap();
        let sid = source_id.clone();
        let rid = remote_id.clone();
        app.runtime_mut().update(move |s, _| {
            s.drop_remote_list(&sid, &rid);
        });
        assert!(app.state().remote_list(&source_id, &remote_id).is_none());
        assert_eq!(app.state().custom_lists.len(), 1);

        // Verify read-only account permissions when connected as qa-ro.
        let ro_acct = pollster::block_on(async {
            crate::api::Client::new(&server)
                .unwrap()
                .login(&user_ro, &pass_ro)
                .await
                .unwrap()
        });
        assert!(!ro_acct.permissions.can_manage_collections());
        assert!(!ro_acct.permissions.can_delete_collections());
    }
}
