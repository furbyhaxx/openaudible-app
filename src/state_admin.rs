use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hobel::{FileDialogOptions, FileHandle, TextEdit, Tx};
use serde::{Deserialize, Serialize};

use super::State;
use super::storage::background;
use crate::api::Client;
use crate::api::admin::{
    AdminLibrary, AdminPermissions, MetadataPatchOutcome, MetadataSnapshot, UploadFilePart,
    UploadPayload, is_cancelled_error, is_denied_error,
};
use crate::model::{AppTab, Book, Route};
use crate::sources::tag_server_book;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdminTab {
    #[default]
    Metadata,
    Upload,
    Libraries,
}

impl AdminTab {
    pub const ALL: [Self; 3] = [Self::Metadata, Self::Upload, Self::Libraries];

    pub fn index(self) -> usize {
        match self {
            Self::Metadata => 0,
            Self::Upload => 1,
            Self::Libraries => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum UploadJobStatus {
    #[default]
    Staged,
    Uploading,
    Interrupted,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PersistedUploadFile {
    pub name: String,
    pub path: Option<String>,
    pub uri: Option<String>,
    pub mime: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PersistedUploadJob {
    pub id: String,
    pub source_id: String,
    pub library_id: String,
    pub library_name: String,
    pub folder_id: String,
    pub folder_path: String,
    pub title: String,
    pub author: String,
    pub series: String,
    pub files: Vec<PersistedUploadFile>,
    pub status: UploadJobStatus,
    pub error: Option<String>,
}

pub struct AdminState {
    pub permissions: HashMap<String, AdminPermissions>,
    pub active_source: Option<String>,
    pub tab: AdminTab,
    pub busy: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub seq: u64,
    pub libraries: Vec<AdminLibrary>,
    pub server_dirs: Vec<String>,
    pub item_filter: TextEdit,
    pub selected_book_id: Option<String>,
    pub meta_loading: bool,
    pub meta_original: Option<MetadataSnapshot>,
    pub meta_conflict: Option<MetadataSnapshot>,
    pub meta_confirm_open: bool,
    pub meta_delete_confirm: bool,
    pub meta_title: TextEdit,
    pub meta_subtitle: TextEdit,
    pub meta_authors: TextEdit,
    pub meta_narrators: TextEdit,
    pub meta_series: TextEdit,
    pub meta_genres: TextEdit,
    pub meta_year: TextEdit,
    pub meta_language: TextEdit,
    pub meta_description: TextEdit,
    pub upload_library_id: Option<String>,
    pub upload_folder_id: Option<String>,
    pub upload_title: TextEdit,
    pub upload_author: TextEdit,
    pub upload_series: TextEdit,
    pub upload_staged_files: Vec<FileHandle>,
    pub upload_seq: u64,
    pub upload_active_job: Option<String>,
    pub upload_cancel: Option<Arc<AtomicBool>>,
    pub upload_jobs: Vec<PersistedUploadJob>,
    pub upload_handles: HashMap<String, Vec<FileHandle>>,
    pub upload_reattach_job: Option<String>,
    pub new_lib_name: TextEdit,
    pub new_lib_path: TextEdit,
    pub new_lib_provider: String,
    pub renaming_lib_id: Option<String>,
    pub rename_lib_input: TextEdit,
    pub confirm_delete_lib: Option<(String, String)>,
}

impl Default for AdminState {
    fn default() -> Self {
        Self {
            permissions: HashMap::new(),
            active_source: None,
            tab: AdminTab::Metadata,
            busy: false,
            error: None,
            status: None,
            seq: 0,
            libraries: Vec::new(),
            server_dirs: Vec::new(),
            item_filter: TextEdit::new(""),
            selected_book_id: None,
            meta_loading: false,
            meta_original: None,
            meta_conflict: None,
            meta_confirm_open: false,
            meta_delete_confirm: false,
            meta_title: TextEdit::new(""),
            meta_subtitle: TextEdit::new(""),
            meta_authors: TextEdit::new(""),
            meta_narrators: TextEdit::new(""),
            meta_series: TextEdit::new(""),
            meta_genres: TextEdit::new(""),
            meta_year: TextEdit::new(""),
            meta_language: TextEdit::new(""),
            meta_description: TextEdit::new(""),
            upload_library_id: None,
            upload_folder_id: None,
            upload_title: TextEdit::new(""),
            upload_author: TextEdit::new(""),
            upload_series: TextEdit::new(""),
            upload_staged_files: Vec::new(),
            upload_seq: 0,
            upload_active_job: None,
            upload_cancel: None,
            upload_jobs: Vec::new(),
            upload_handles: HashMap::new(),
            upload_reattach_job: None,
            new_lib_name: TextEdit::new(""),
            new_lib_path: TextEdit::new("/audiobooks"),
            new_lib_provider: "audible".into(),
            renaming_lib_id: None,
            rename_lib_input: TextEdit::new(""),
            confirm_delete_lib: None,
        }
    }
}

impl AdminState {
    pub fn mark_restarted_uploads_interrupted(&mut self) {
        for job in &mut self.upload_jobs {
            if job.status == UploadJobStatus::Uploading {
                job.status = UploadJobStatus::Interrupted;
                if job.error.is_none() {
                    job.error = Some(crate::t!("admin.upload_interrupted_restart").into());
                }
            }
        }
    }
}

impl State {
    pub fn admin_permissions(&self, source_id: &str) -> AdminPermissions {
        self.admin
            .permissions
            .get(source_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_server_permissions(&mut self, source_id: &str, perms: AdminPermissions) {
        self.admin.permissions.insert(source_id.to_owned(), perms);
    }

    pub fn can_manage_server(&self, source_id: &str) -> bool {
        self.server_sources
            .iter()
            .any(|s| s.id == source_id && s.enabled)
            && self.server_sessions.contains_key(source_id)
            && self
                .admin
                .permissions
                .get(source_id)
                .is_some_and(AdminPermissions::can_manage_any)
    }

    pub fn admin_screen_title(&self, source_id: &str) -> String {
        self.server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| crate::tf!("admin.screen_title", "name" => s.name))
            .unwrap_or_else(|| crate::t!("admin.manage_server").into())
    }

    pub fn admin_source_books(&self, source_id: &str) -> Vec<&Book> {
        let query = self.admin.item_filter.text.trim().to_lowercase();
        let Some(books) = self.source_books.get(source_id) else {
            return Vec::new();
        };
        books
            .iter()
            .filter(|b| {
                query.is_empty()
                    || b.title.to_lowercase().contains(&query)
                    || b.author.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn admin_meta_draft(&self) -> MetadataSnapshot {
        let base = self.admin.meta_original.as_ref();
        MetadataSnapshot {
            item_id: base.map_or_default(|s| s.item_id.clone()),
            updated_at: base.map_or(0, |s| s.updated_at),
            title: self.admin.meta_title.text.clone(),
            subtitle: self.admin.meta_subtitle.text.clone(),
            authors: self.admin.meta_authors.text.clone(),
            narrators: self.admin.meta_narrators.text.clone(),
            series: self.admin.meta_series.text.clone(),
            genres: self.admin.meta_genres.text.clone(),
            published_year: self.admin.meta_year.text.clone(),
            language: self.admin.meta_language.text.clone(),
            description: self.admin.meta_description.text.clone(),
        }
    }

    pub(super) fn reset_admin_transient(&mut self) {
        self.admin.seq += 1;
        self.admin.upload_seq += 1;
        if let Some(flag) = self.admin.upload_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        self.admin.upload_active_job = None;
        self.admin.busy = false;
        self.admin.meta_loading = false;
        self.admin.error = None;
        self.admin.status = None;
        self.admin.libraries.clear();
        self.admin.server_dirs.clear();
        self.admin.selected_book_id = None;
        self.admin.meta_original = None;
        self.admin.meta_conflict = None;
        self.admin.meta_confirm_open = false;
        self.admin.meta_delete_confirm = false;
        self.admin.renaming_lib_id = None;
        self.admin.confirm_delete_lib = None;
        self.admin.upload_staged_files.clear();
        self.admin.upload_reattach_job = None;
    }

    pub(super) fn cancel_admin_for_source(&mut self, source_id: &str) {
        if self.admin.active_source.as_deref() == Some(source_id) {
            self.admin.seq += 1;
            self.admin.busy = false;
            self.admin.meta_loading = false;
            self.admin.meta_confirm_open = false;
            self.admin.meta_delete_confirm = false;
            self.admin.confirm_delete_lib = None;
            self.admin.renaming_lib_id = None;
            if matches!(
                self.nav.active_stack().current(),
                Route::ServerAdmin(id) if id == source_id
            ) {
                self.nav.active_stack_mut().pop();
            }
        }
        if let Some(active_job_id) = self.admin.upload_active_job.clone()
            && self
                .admin
                .upload_jobs
                .iter()
                .any(|j| j.id == active_job_id && j.source_id == source_id)
        {
            self.admin.upload_seq += 1;
            if let Some(flag) = self.admin.upload_cancel.take() {
                flag.store(true, Ordering::Release);
            }
            self.admin.upload_active_job = None;
            if let Some(job) = self
                .admin
                .upload_jobs
                .iter_mut()
                .find(|j| j.id == active_job_id)
            {
                job.status = UploadJobStatus::Interrupted;
                job.error = Some(crate::t!("admin.upload_cancelled").into());
            }
            self.save_preferences();
        }
    }

    pub(super) fn clear_admin_for_source(&mut self, source_id: &str, remove_uploads: bool) {
        self.cancel_admin_for_source(source_id);
        self.admin.permissions.remove(source_id);
        if self.admin.active_source.as_deref() == Some(source_id) {
            self.admin.active_source = None;
            self.reset_admin_transient();
        }
        if remove_uploads {
            let removed_ids: Vec<String> = self
                .admin
                .upload_jobs
                .iter()
                .filter(|j| j.source_id == source_id)
                .map(|j| j.id.clone())
                .collect();
            self.admin.upload_jobs.retain(|j| j.source_id != source_id);
            for id in removed_ids {
                self.admin.upload_handles.remove(&id);
            }
        }
        self.save_preferences();
    }

    fn admin_client(&mut self, source_id: &str, tx: &mut Tx) -> Option<Client> {
        if !self
            .server_sources
            .iter()
            .any(|s| s.id == source_id && s.enabled)
        {
            let msg: String = crate::t!("admin.error_source_paused").into();
            self.admin.error = Some(msg.clone());
            self.toast(msg, tx);
            return None;
        }
        let Some(client) = self.client_for(source_id) else {
            let msg: String = crate::t!("toast.sign_in_reconnect").into();
            self.admin.error = Some(msg.clone());
            self.toast(msg, tx);
            return None;
        };
        Some(client)
    }

    fn begin_admin_request(&mut self) -> (u64, u64) {
        self.admin.seq += 1;
        (self.admin.seq, self.connection_seq)
    }

    fn admin_attempt_current(&self, source_id: &str, seq: u64, conn_seq: u64) -> bool {
        self.admin.active_source.as_deref() == Some(source_id)
            && self.admin.seq == seq
            && self.connection_seq == conn_seq
    }

    fn handle_admin_error(&mut self, source_id: &str, err: &crate::api::Error, tx: &mut Tx) {
        let msg = if is_denied_error(err) {
            crate::t!("admin.error_denied").to_owned()
        } else {
            err.to_string()
        };
        self.admin.error = Some(msg.clone());
        self.admin.status = None;
        self.toast(msg, tx);
        if is_denied_error(err) {
            self.refresh_admin_permissions(source_id);
        }
    }

    fn refresh_admin_permissions(&mut self, source_id: &str) {
        let Some(client) = self.client_for(source_id) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.to_owned();
        let conn = self.connection_seq;
        background("admin-perms", async move {
            let Ok(perms) = client.fetch_permissions().await else {
                return;
            };
            handle.update_if(move |state, _| {
                if state.connection_seq != conn || !state.server_sessions.contains_key(&sid) {
                    return false;
                }
                state.set_server_permissions(&sid, perms);
                state.save_preferences();
                true
            });
        });
    }

    pub fn open_server_admin(&mut self, source_id: &str, tx: &mut Tx) {
        if !self.can_manage_server(source_id) {
            self.toast(crate::t!("admin.error_denied"), tx);
            return;
        }
        if self.admin.active_source.as_deref() != Some(source_id) {
            self.reset_admin_transient();
            self.admin.active_source = Some(source_id.to_owned());
        }
        let perms = self.admin_permissions(source_id);
        self.admin.tab = if perms.can_edit_metadata() {
            AdminTab::Metadata
        } else if perms.can_upload() {
            AdminTab::Upload
        } else {
            AdminTab::Libraries
        };
        self.select_tab(AppTab::Settings);
        if !matches!(
            self.nav.active_stack().current(),
            Route::ServerAdmin(id) if id == source_id
        ) {
            self.nav.push(Route::ServerAdmin(source_id.to_owned()));
        }
        self.refresh_admin_overview(source_id, tx);
    }

    pub fn set_admin_tab(&mut self, tab: AdminTab) {
        self.admin.tab = tab;
        self.admin.error = None;
        self.admin.confirm_delete_lib = None;
        self.admin.meta_confirm_open = false;
        self.admin.meta_delete_confirm = false;
    }

    pub fn refresh_admin_overview(&mut self, source_id: &str, tx: &mut Tx) {
        let Some(client) = self.admin_client(source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.to_owned();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_loading").into());
        if !background("admin-overview", async move {
            let perms_res = client.fetch_permissions().await;
            let libs_res = client.fetch_admin_libraries().await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                state.admin.status = None;
                if let Ok(perms) = perms_res {
                    state.set_server_permissions(&sid, perms);
                    state.save_preferences();
                }
                match libs_res {
                    Ok(libs) => state.apply_admin_libraries(&sid, libs),
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
            self.admin.status = None;
            self.admin.error = Some(crate::t!("toast.sync_start_error").into());
        }
    }

    pub(crate) fn apply_admin_libraries(&mut self, source_id: &str, libs: Vec<AdminLibrary>) {
        self.admin.libraries = libs;
        let preferred_lib = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .and_then(|s| s.library_id.clone());
        let selected_valid = self
            .admin
            .upload_library_id
            .as_ref()
            .is_some_and(|id| self.admin.libraries.iter().any(|l| &l.id == id));
        if !selected_valid {
            self.admin.upload_library_id = preferred_lib
                .filter(|id| self.admin.libraries.iter().any(|l| &l.id == id))
                .or_else(|| {
                    self.admin
                        .libraries
                        .iter()
                        .find(|l| l.media_type == "book")
                        .or_else(|| self.admin.libraries.first())
                        .map(|l| l.id.clone())
                });
        }
        self.sync_upload_folder_selection();
    }

    fn sync_upload_folder_selection(&mut self) {
        let Some(lib_id) = self.admin.upload_library_id.as_deref() else {
            self.admin.upload_folder_id = None;
            return;
        };
        let Some(lib) = self.admin.libraries.iter().find(|l| l.id == lib_id) else {
            self.admin.upload_folder_id = None;
            return;
        };
        let valid = self
            .admin
            .upload_folder_id
            .as_ref()
            .is_some_and(|fid| lib.folders.iter().any(|f| &f.id == fid));
        if !valid {
            self.admin.upload_folder_id = lib.folders.first().map(|f| f.id.clone());
        }
    }

    pub fn select_upload_library(&mut self, library_id: String) {
        self.admin.upload_library_id = Some(library_id);
        self.admin.upload_folder_id = None;
        self.sync_upload_folder_selection();
    }

    pub fn select_upload_folder(&mut self, folder_id: String) {
        self.admin.upload_folder_id = Some(folder_id);
    }

    pub fn select_admin_item(&mut self, source_id: &str, book_id: &str, tx: &mut Tx) {
        if !self.admin_permissions(source_id).can_edit_metadata()
            && !self.admin_permissions(source_id).can_delete()
        {
            self.handle_admin_error(source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(remote_id) = self
            .source_books
            .get(source_id)
            .and_then(|books| books.iter().find(|b| b.id == book_id))
            .and_then(|b| b.remote_id.clone())
        else {
            return;
        };
        let Some(client) = self.admin_client(source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.to_owned();
        let bid = book_id.to_owned();
        let (seq, conn) = self.begin_admin_request();
        self.admin.selected_book_id = Some(bid.clone());
        self.admin.meta_loading = true;
        self.admin.meta_confirm_open = false;
        self.admin.meta_delete_confirm = false;
        self.admin.meta_conflict = None;
        self.admin.error = None;
        if !background("admin-item-meta", async move {
            let result = client.fetch_item_metadata_snapshot(&remote_id).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.meta_loading = false;
                match result {
                    Ok(snapshot) => state.load_metadata_snapshot(snapshot),
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.meta_loading = false;
            self.admin.error = Some(crate::t!("toast.could_not_load_details").into());
        }
    }

    pub(crate) fn load_metadata_snapshot(&mut self, snapshot: MetadataSnapshot) {
        self.admin.meta_title = TextEdit::new(&snapshot.title);
        self.admin.meta_subtitle = TextEdit::new(&snapshot.subtitle);
        self.admin.meta_authors = TextEdit::new(&snapshot.authors);
        self.admin.meta_narrators = TextEdit::new(&snapshot.narrators);
        self.admin.meta_series = TextEdit::new(&snapshot.series);
        self.admin.meta_genres = TextEdit::new(&snapshot.genres);
        self.admin.meta_year = TextEdit::new(&snapshot.published_year);
        self.admin.meta_language = TextEdit::new(&snapshot.language);
        self.admin.meta_description = TextEdit::new(&snapshot.description);
        self.admin.meta_original = Some(snapshot);
        self.admin.meta_conflict = None;
        self.admin.meta_confirm_open = false;
        self.admin.error = None;
    }

    pub fn reset_metadata_draft(&mut self) {
        if let Some(orig) = self.admin.meta_original.clone() {
            self.load_metadata_snapshot(orig);
        }
    }

    pub fn open_metadata_preview(&mut self, tx: &mut Tx) {
        let Some(orig) = &self.admin.meta_original else {
            return;
        };
        let draft = self.admin_meta_draft();
        if draft.title.trim().is_empty() {
            self.admin.error = Some(crate::t!("admin.error_title_required").into());
            return;
        }
        if orig.diff(&draft).is_empty() {
            self.toast(crate::t!("admin.no_metadata_changes"), tx);
            return;
        }
        self.admin.error = None;
        self.admin.meta_confirm_open = true;
    }

    pub fn cancel_metadata_preview(&mut self) {
        self.admin.meta_confirm_open = false;
    }

    pub fn accept_server_metadata_copy(&mut self) {
        if let Some(conflict) = self.admin.meta_conflict.take() {
            self.load_metadata_snapshot(conflict);
        }
    }

    pub fn save_admin_metadata(&mut self, force_overwrite: bool, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_edit_metadata() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(orig) = self.admin.meta_original.clone() else {
            return;
        };
        let draft = self.admin_meta_draft();
        if draft.title.trim().is_empty() {
            self.admin.error = Some(crate::t!("admin.error_title_required").into());
            return;
        }
        let expected_updated_at = if force_overwrite {
            self.admin
                .meta_conflict
                .as_ref()
                .map(|c| c.updated_at)
                .or(Some(orig.updated_at))
        } else {
            Some(orig.updated_at)
        };
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let item_id = orig.item_id.clone();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_saving_metadata").into());
        if !background("admin-save-meta", async move {
            let result = client
                .patch_item_metadata(&item_id, expected_updated_at, &draft)
                .await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                state.admin.status = None;
                match result {
                    Ok(MetadataPatchOutcome::Updated { book, snapshot }) => {
                        state.apply_admin_item_update(&sid, book, snapshot);
                        state.toast(crate::t!("admin.metadata_saved"), tx);
                    }
                    Ok(MetadataPatchOutcome::Conflict(server_snapshot)) => {
                        state.admin.meta_confirm_open = false;
                        state.admin.meta_conflict = Some(server_snapshot);
                        state.admin.error = Some(crate::t!("admin.conflict_notice").into());
                    }
                    Err(err) => {
                        state.admin.meta_confirm_open = false;
                        state.handle_admin_error(&sid, &err, tx);
                    }
                }
                true
            });
        }) {
            self.admin.busy = false;
            self.admin.status = None;
            self.admin.error = Some(crate::t!("toast.sync_start_error").into());
        }
    }

    pub(crate) fn apply_admin_item_update(
        &mut self,
        source_id: &str,
        raw_book: Book,
        snapshot: MetadataSnapshot,
    ) {
        let source_name = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| raw_book.source_name.clone());
        let mut updated = tag_server_book(raw_book, source_id, &source_name);
        if let Some(books) = self.source_books.get_mut(source_id) {
            if let Some(slot) = books.iter_mut().find(|b| b.id == updated.id) {
                // Preserve local playback position and finished state (especially when sync is off).
                updated.position = slot.position;
                updated.finished = slot.finished;
                updated.last_listened_at = slot.last_listened_at;
                *slot = updated.clone();
            } else {
                books.push(updated.clone());
            }
        }
        if let Some(detail) = self.detail_cache.get_mut(&updated.id) {
            *detail = updated.clone();
        }
        self.rebuild_merged_catalog();
        self.load_metadata_snapshot(snapshot);
    }

    pub fn request_delete_admin_item(&mut self) {
        self.admin.meta_delete_confirm = true;
    }

    pub fn cancel_delete_admin_item(&mut self) {
        self.admin.meta_delete_confirm = false;
    }

    pub fn confirm_delete_admin_item(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_delete() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(orig) = self.admin.meta_original.clone() else {
            return;
        };
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let remote_id = orig.item_id.clone();
        let local_book_id = format!("{source_id}:{remote_id}");
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.meta_delete_confirm = false;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_deleting_item").into());
        if !background("admin-delete-item", async move {
            let result = client.delete_library_item(&remote_id, true).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                state.admin.status = None;
                match result {
                    Ok(()) => {
                        state.remove_admin_deleted_item(&sid, &local_book_id);
                        state.toast(crate::t!("admin.item_deleted"), tx);
                    }
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
            self.admin.status = None;
            self.admin.error = Some(crate::t!("toast.sync_start_error").into());
        }
    }

    pub(crate) fn remove_admin_deleted_item(&mut self, source_id: &str, book_id: &str) {
        if let Some(books) = self.source_books.get_mut(source_id) {
            books.retain(|b| b.id != book_id);
        }
        self.detail_cache.remove(book_id);
        self.favorites.retain(|id| id != book_id);
        self.queue.retain(|id| id != book_id);
        for list in &mut self.custom_lists {
            list.book_ids.retain(|id| id != book_id);
        }
        if self.admin.selected_book_id.as_deref() == Some(book_id) {
            self.admin.selected_book_id = None;
            self.admin.meta_original = None;
            self.admin.meta_conflict = None;
            self.admin.meta_confirm_open = false;
        }
        self.save_preferences();
        self.rebuild_merged_catalog();
    }

    pub fn pick_upload_files(&mut self, tx: &mut Tx) {
        let mut opts = FileDialogOptions::new();
        opts.title = crate::t!("admin.pick_audio_files").into();
        let source_id = self.admin.active_source.clone();
        let reattach_job = self.admin.upload_reattach_job.take();
        tx.pick_files(opts, move |s: &mut State, res, tx| {
            let Some(sid) = source_id else {
                return;
            };
            if s.admin.active_source.as_deref() != Some(&sid) {
                return;
            }
            match res {
                Ok(Some(handles)) if !handles.is_empty() => {
                    if let Some(job_id) = reattach_job {
                        s.admin.upload_handles.insert(job_id.clone(), handles);
                        s.retry_upload_job(&job_id, tx);
                        return;
                    }
                    if s.admin.upload_title.text.trim().is_empty()
                        && let Some(first) = handles.first()
                    {
                        let stem = first
                            .name()
                            .rsplit_once('.')
                            .map_or(first.name(), |(s, _)| s)
                            .trim();
                        if !stem.is_empty() {
                            s.admin.upload_title = TextEdit::new(stem);
                        }
                    }
                    s.admin.upload_staged_files.extend(handles);
                    s.admin.error = None;
                }
                Ok(_) => {}
                Err(err) => {
                    s.admin.error = Some(err.to_string());
                }
            }
        });
    }

    pub fn remove_staged_upload_file(&mut self, index: usize) {
        if index < self.admin.upload_staged_files.len() {
            self.admin.upload_staged_files.remove(index);
        }
    }

    pub fn start_upload(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_upload() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        if self.admin.upload_active_job.is_some() {
            return;
        }
        let title = self.admin.upload_title.text.trim().to_owned();
        if title.is_empty() {
            self.admin.error = Some(crate::t!("admin.error_title_required").into());
            return;
        }
        if self.admin.upload_staged_files.is_empty() {
            self.admin.error = Some(crate::t!("admin.error_files_required").into());
            return;
        }
        let Some(library_id) = self.admin.upload_library_id.clone() else {
            self.admin.error = Some(crate::t!("admin.error_library_required").into());
            return;
        };
        let Some(folder_id) = self.admin.upload_folder_id.clone() else {
            self.admin.error = Some(crate::t!("admin.error_folder_required").into());
            return;
        };
        let lib = self
            .admin
            .libraries
            .iter()
            .find(|l| l.id == library_id)
            .cloned();
        let library_name = lib.as_ref().map_or_default(|l| l.name.clone());
        let folder_path = lib
            .as_ref()
            .and_then(|l| l.folders.iter().find(|f| f.id == folder_id))
            .map_or_default(|f| f.full_path.clone());

        let handles = std::mem::take(&mut self.admin.upload_staged_files);
        let files: Vec<PersistedUploadFile> = handles
            .iter()
            .map(|h| PersistedUploadFile {
                name: h.name().to_owned(),
                path: h.path().map(|p| p.to_string_lossy().into_owned()),
                uri: h.uri().map(str::to_owned),
                mime: h.mime().unwrap_or("application/octet-stream").to_owned(),
                size: h.size().unwrap_or(0),
            })
            .collect();
        let job_id = format!("up-{}", uuid::Uuid::new_v4().simple());
        let job = PersistedUploadJob {
            id: job_id.clone(),
            source_id: source_id.clone(),
            library_id,
            library_name,
            folder_id,
            folder_path,
            title,
            author: self.admin.upload_author.text.trim().to_owned(),
            series: self.admin.upload_series.text.trim().to_owned(),
            files,
            status: UploadJobStatus::Staged,
            error: None,
        };
        self.admin.upload_handles.insert(job_id.clone(), handles);
        self.admin.upload_jobs.push(job);
        self.admin.upload_title = TextEdit::new("");
        self.admin.upload_author = TextEdit::new("");
        self.admin.upload_series = TextEdit::new("");
        self.save_preferences();
        self.run_upload_job(&job_id, tx);
    }

    pub fn retry_upload_job(&mut self, job_id: &str, tx: &mut Tx) {
        if self.admin.upload_active_job.is_some() {
            return;
        }
        let Some(job) = self
            .admin
            .upload_jobs
            .iter()
            .find(|j| j.id == job_id)
            .cloned()
        else {
            return;
        };
        if !self.admin_permissions(&job.source_id).can_upload() {
            self.handle_admin_error(&job.source_id, &crate::api::status_error(403), tx);
            return;
        }
        if !self.admin.upload_handles.contains_key(job_id) {
            let mut reopened = Vec::with_capacity(job.files.len());
            for file in &job.files {
                let handle = file
                    .path
                    .as_deref()
                    .map(FileHandle::from_path)
                    .or_else(|| {
                        file.uri
                            .as_deref()
                            .and_then(|uri| FileHandle::from_uri(&file.name, uri))
                    })
                    .map(|h| h.with_mime(&file.mime));
                if let Some(h) = handle {
                    reopened.push(h);
                }
            }
            if reopened.len() == job.files.len() && !reopened.is_empty() {
                self.admin
                    .upload_handles
                    .insert(job_id.to_owned(), reopened);
            } else {
                self.admin.upload_reattach_job = Some(job_id.to_owned());
                self.pick_upload_files(tx);
                return;
            }
        }
        self.run_upload_job(job_id, tx);
    }

    fn run_upload_job(&mut self, job_id: &str, tx: &mut Tx) {
        let Some(idx) = self.admin.upload_jobs.iter().position(|j| j.id == job_id) else {
            return;
        };
        let source_id = self.admin.upload_jobs[idx].source_id.clone();
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handles) = self.admin.upload_handles.get(job_id).cloned() else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };

        self.admin.upload_seq += 1;
        let upload_seq = self.admin.upload_seq;
        let conn = self.connection_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.admin.upload_cancel = Some(cancel.clone());
        self.admin.upload_active_job = Some(job_id.to_owned());
        self.admin.upload_jobs[idx].status = UploadJobStatus::Uploading;
        self.admin.upload_jobs[idx].error = None;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_uploading").into());
        self.save_preferences();

        let job_snapshot = self.admin.upload_jobs[idx].clone();
        let jid = job_id.to_owned();
        if !background("admin-upload", async move {
            let mut parts = Vec::with_capacity(handles.len());
            for (h, meta) in handles.into_iter().zip(&job_snapshot.files) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                match h.read().await {
                    Ok(bytes) => parts.push(UploadFilePart {
                        name: meta.name.clone(),
                        mime: meta.mime.clone(),
                        bytes,
                    }),
                    Err(err) => {
                        let msg = err.to_string();
                        handle.update_if(move |state, tx| {
                            state.finish_upload_job(
                                &jid,
                                &source_id,
                                upload_seq,
                                conn,
                                Err(crate::api::Error::from(msg)),
                                tx,
                            )
                        });
                        return;
                    }
                }
            }
            let payload = UploadPayload {
                library_id: job_snapshot.library_id.clone(),
                folder_id: job_snapshot.folder_id.clone(),
                title: job_snapshot.title.clone(),
                author: job_snapshot.author.clone(),
                series: job_snapshot.series.clone(),
                files: parts,
            };
            let result = client.upload_item(&payload, Some(cancel)).await;
            let scan_after = result.is_ok();
            if scan_after {
                let _ = client.scan_server_library(&job_snapshot.library_id).await;
            }
            handle.update_if(move |state, tx| {
                state.finish_upload_job(&jid, &source_id, upload_seq, conn, result, tx)
            });
        }) {
            self.admin.upload_active_job = None;
            self.admin.upload_cancel = None;
            self.admin.status = None;
            self.admin.upload_jobs[idx].status = UploadJobStatus::Failed;
            self.admin.upload_jobs[idx].error = Some(crate::t!("toast.sync_start_error").into());
            self.save_preferences();
        }
    }

    fn finish_upload_job(
        &mut self,
        job_id: &str,
        source_id: &str,
        upload_seq: u64,
        conn_seq: u64,
        result: Result<(), crate::api::Error>,
        tx: &mut Tx,
    ) -> bool {
        if self.admin.upload_seq != upload_seq || self.connection_seq != conn_seq {
            return false;
        }
        self.admin.upload_active_job = None;
        self.admin.upload_cancel = None;
        self.admin.status = None;
        match result {
            Ok(()) => {
                self.admin.upload_jobs.retain(|j| j.id != job_id);
                self.admin.upload_handles.remove(job_id);
                self.save_preferences();
                self.toast(crate::t!("admin.upload_done"), tx);
                if self
                    .server_sources
                    .iter()
                    .any(|s| s.id == source_id && s.enabled)
                {
                    self.refresh_server_source(source_id, tx);
                }
            }
            Err(err) => {
                let cancelled = is_cancelled_error(&err);
                let msg = if cancelled {
                    crate::t!("admin.upload_cancelled").to_owned()
                } else if is_denied_error(&err) {
                    crate::t!("admin.error_denied").to_owned()
                } else {
                    err.to_string()
                };
                if let Some(job) = self.admin.upload_jobs.iter_mut().find(|j| j.id == job_id) {
                    job.status = if cancelled {
                        UploadJobStatus::Interrupted
                    } else {
                        UploadJobStatus::Failed
                    };
                    job.error = Some(msg.clone());
                }
                self.save_preferences();
                if !cancelled {
                    self.handle_admin_error(source_id, &err, tx);
                }
            }
        }
        true
    }

    pub fn cancel_active_upload(&mut self, tx: &mut Tx) {
        let Some(job_id) = self.admin.upload_active_job.take() else {
            return;
        };
        self.admin.upload_seq += 1;
        if let Some(flag) = self.admin.upload_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        self.admin.status = None;
        if let Some(job) = self.admin.upload_jobs.iter_mut().find(|j| j.id == job_id) {
            job.status = UploadJobStatus::Interrupted;
            job.error = Some(crate::t!("admin.upload_cancelled").into());
        }
        self.save_preferences();
        self.toast(crate::t!("admin.upload_cancelled"), tx);
    }

    pub fn discard_upload_job(&mut self, job_id: &str) {
        if self.admin.upload_active_job.as_deref() == Some(job_id) {
            return;
        }
        self.admin.upload_jobs.retain(|j| j.id != job_id);
        self.admin.upload_handles.remove(job_id);
        self.save_preferences();
    }

    pub fn browse_server_folders(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_manage_libraries() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let path = self.admin.new_lib_path.text.trim().to_owned();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        if !background("admin-dirs", async move {
            let result = client.fetch_server_directories(&path).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&source_id, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                match result {
                    Ok(dirs) => state.admin.server_dirs = dirs,
                    Err(err) => state.handle_admin_error(&source_id, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
        }
    }

    pub fn pick_server_dir(&mut self, path: &str) {
        self.admin.new_lib_path = TextEdit::new(path);
    }

    pub fn set_new_lib_provider(&mut self, provider: &str) {
        self.admin.new_lib_provider = provider.to_owned();
    }

    pub fn create_server_library(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_manage_libraries() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let name = self.admin.new_lib_name.text.trim().to_owned();
        let path = self.admin.new_lib_path.text.trim().to_owned();
        let provider = self.admin.new_lib_provider.clone();
        if name.is_empty() || path.is_empty() {
            self.admin.error = Some(crate::t!("admin.error_library_fields").into());
            return;
        }
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_creating_library").into());
        if !background("admin-create-lib", async move {
            let result = client.create_library(&name, &path, &provider).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                state.admin.status = None;
                match result {
                    Ok(lib) => {
                        let created_name = lib.name.clone();
                        state.admin.libraries.push(lib);
                        state.admin.new_lib_name = TextEdit::new("");
                        state.sync_upload_folder_selection();
                        state.toast(
                            crate::tf!("admin.library_created", "name" => created_name),
                            tx,
                        );
                    }
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
            self.admin.status = None;
        }
    }

    pub fn begin_rename_library(&mut self, lib_id: &str, current_name: &str) {
        self.admin.renaming_lib_id = Some(lib_id.to_owned());
        self.admin.rename_lib_input = TextEdit::new(current_name);
        self.admin.confirm_delete_lib = None;
    }

    pub fn cancel_rename_library(&mut self) {
        self.admin.renaming_lib_id = None;
    }

    pub fn confirm_rename_library(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_manage_libraries() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(lib_id) = self.admin.renaming_lib_id.clone() else {
            return;
        };
        let new_name = self.admin.rename_lib_input.text.trim().to_owned();
        if new_name.is_empty() {
            self.admin.error = Some(crate::t!("admin.error_library_name_required").into());
            return;
        }
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        if !background("admin-rename-lib", async move {
            let result = client.rename_library(&lib_id, &new_name).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                match result {
                    Ok(updated) => {
                        let name = updated.name.clone();
                        if let Some(slot) = state
                            .admin
                            .libraries
                            .iter_mut()
                            .find(|l| l.id == updated.id)
                        {
                            *slot = updated.clone();
                        }
                        let mut prefs_changed = false;
                        for cfg in &mut state.server_sources {
                            if cfg.library_id.as_deref() == Some(&updated.id) {
                                cfg.library_name = Some(name.clone());
                                prefs_changed = true;
                            }
                        }
                        if prefs_changed {
                            state.save_preferences();
                        }
                        state.admin.renaming_lib_id = None;
                        state.toast(crate::tf!("admin.library_renamed", "name" => name), tx);
                    }
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
        }
    }

    pub fn scan_admin_library(&mut self, lib_id: &str, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_manage_libraries() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let lid = lib_id.to_owned();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.error = None;
        self.admin.status = Some(crate::t!("admin.status_scanning_library").into());
        if !background("admin-scan-lib", async move {
            let result = client.scan_server_library(&lid).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                state.admin.status = None;
                match result {
                    Ok(()) => {
                        state.toast(crate::t!("admin.library_scan_started"), tx);
                        if state
                            .server_sources
                            .iter()
                            .any(|s| s.id == sid && s.library_id.as_deref() == Some(&lid))
                        {
                            state.refresh_server_source(&sid, tx);
                        }
                    }
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
            self.admin.status = None;
        }
    }

    pub fn request_delete_library(&mut self, lib_id: &str, lib_name: &str) {
        self.admin.confirm_delete_lib = Some((lib_id.to_owned(), lib_name.to_owned()));
        self.admin.renaming_lib_id = None;
    }

    pub fn cancel_delete_library(&mut self) {
        self.admin.confirm_delete_lib = None;
    }

    pub fn confirm_delete_library(&mut self, tx: &mut Tx) {
        let Some(source_id) = self.admin.active_source.clone() else {
            return;
        };
        if !self.admin_permissions(&source_id).can_manage_libraries() {
            self.handle_admin_error(&source_id, &crate::api::status_error(403), tx);
            return;
        }
        let Some((lib_id, lib_name)) = self.admin.confirm_delete_lib.clone() else {
            return;
        };
        let Some(client) = self.admin_client(&source_id, tx) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let sid = source_id.clone();
        let (seq, conn) = self.begin_admin_request();
        self.admin.busy = true;
        self.admin.confirm_delete_lib = None;
        self.admin.error = None;
        if !background("admin-delete-lib", async move {
            let result = client.delete_library(&lib_id).await;
            handle.update_if(move |state, tx| {
                if !state.admin_attempt_current(&sid, seq, conn) {
                    return false;
                }
                state.admin.busy = false;
                match result {
                    Ok(()) => {
                        state.admin.libraries.retain(|l| l.id != lib_id);
                        if state.admin.upload_library_id.as_deref() == Some(&lib_id) {
                            state.admin.upload_library_id = None;
                            state.apply_admin_libraries(&sid, state.admin.libraries.clone());
                        }
                        state.toast(crate::tf!("admin.library_deleted", "name" => lib_name), tx);
                    }
                    Err(err) => state.handle_admin_error(&sid, &err, tx),
                }
                true
            });
        }) {
            self.admin.busy = false;
        }
    }
}

#[cfg(test)]
mod admin_tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use hobel::prefs::Prefs;
    use hobel::test::TestApp;
    use hobel::{FileHandle, TextEdit};

    use super::*;
    use crate::api::admin::{AdminLibraryFolder, MetadataSnapshot};
    use crate::i18n::LanguageMode;
    use crate::model::{AuthSession, demo_books};
    use crate::sources::{ServerSourceConfig, SourceKind};
    use crate::spec;

    fn server_state(perms: AdminPermissions) -> State {
        let mut state = State::default();
        state.onboarding.open = false;
        state.server_sources.push(ServerSourceConfig {
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            media_type: "book".into(),
            id: "srv-1".into(),
            name: "Home ABS".into(),
            server: "http://127.0.0.1:1".into(),
            username: "tester".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("QA Audiobooks".into()),
            enabled: true,
        });
        state.server_sessions.insert(
            "srv-1".into(),
            AuthSession {
                refresh_token: None,
                is_admin: Default::default(),
                server: "http://127.0.0.1:1".into(),
                username: "tester".into(),
                token: "tok".into(),
            },
        );
        state.set_server_permissions("srv-1", perms);
        let mut book = demo_books().remove(0);
        book.id = "srv-1:item-1".into();
        book.remote_id = Some("item-1".into());
        book.source_id = "srv-1".into();
        book.source_name = "Home ABS".into();
        book.source_kind = SourceKind::Server;
        book.position = 123.0;
        book.finished = false;
        book.last_listened_at = 42_000;
        state.source_books.insert("srv-1".into(), vec![book]);
        state.rebuild_merged_catalog();
        state
    }

    #[test]
    fn listener_cannot_open_admin_from_profile_source_actions() {
        let state = server_state(AdminPermissions {
            user_type: "user".into(),
            download: true,
            ..Default::default()
        });
        let mut app = TestApp::phone(state, spec().view);
        app.tap_key("Profile");
        app.settle();
        assert!(app.find_key("src-admin-srv-1").is_none());
        app.runtime_mut()
            .update(|s, tx| s.open_server_admin("srv-1", tx));
        app.settle();
        assert_eq!(app.state().nav.active_stack().current(), &Route::Root);
    }

    #[test]
    fn editor_sees_metadata_only_and_is_denied_upload_and_libraries() {
        let state = server_state(AdminPermissions {
            user_type: "user".into(),
            update: true,
            ..Default::default()
        });
        let mut app = TestApp::phone(state, spec().view);
        app.tap_key("Profile");
        app.settle();
        app.tap_key("src-admin-srv-1");
        app.settle();
        assert_eq!(
            app.state().nav.active_stack().current(),
            &Route::ServerAdmin("srv-1".into())
        );
        app.key("admin-item-picker");
        app.runtime_mut()
            .update(|s, _| s.set_admin_tab(AdminTab::Upload));
        app.settle();
        app.key("admin-upload-denied");
        app.runtime_mut()
            .update(|s, _| s.set_admin_tab(AdminTab::Libraries));
        app.settle();
        app.key("admin-libraries-denied");
        app.assert_a11y_guidelines();
    }

    fn scroll_and_tap(app: &mut TestApp<State>, key: &str) {
        for _ in 0..20 {
            if app
                .find_key(key)
                .is_some_and(|e| e.visible[3] > 0.0 && e.visible[3] >= e.rect[3] - 1.0)
            {
                app.tap_key(key);
                app.settle();
                return;
            }
            app.drag((195.0, 600.0), (195.0, 260.0), 40);
            app.settle();
        }
        app.tap_key(key);
        app.settle();
    }

    fn scroll_to_top(app: &mut TestApp<State>) {
        for _ in 0..16 {
            app.drag((195.0, 260.0), (195.0, 660.0), 40);
            app.settle();
        }
    }
    #[test]
    fn admin_metadata_preview_conflict_sync_off_and_restart_recovery_work() {
        let state = server_state(AdminPermissions {
            user_type: "root".into(),
            update: true,
            upload: true,
            delete: true,
            download: true,
            access_all_libraries: true,
        });
        let mut app = TestApp::phone(state, spec().view);
        app.runtime_mut()
            .update(|s, tx| s.set_progress_sync(false, tx));
        app.tap_key("Profile");
        app.settle();
        app.tap_key("src-admin-srv-1");
        app.settle();
        app.runtime_mut().update(|s, _| {
            s.admin.libraries = vec![AdminLibrary {
                id: "lib-1".into(),
                name: "QA Audiobooks".into(),
                media_type: "book".into(),
                provider: "audible".into(),
                folders: vec![AdminLibraryFolder {
                    id: "fol-1".into(),
                    full_path: "/audiobooks/main".into(),
                }],
            }];
            s.admin.upload_library_id = Some("lib-1".into());
            s.admin.upload_folder_id = Some("fol-1".into());
        });
        app.settle();
        app.key("admin-sync-off-note");

        // Load metadata snapshot and edit draft.
        let snap = MetadataSnapshot {
            item_id: "item-1".into(),
            updated_at: 500,
            title: "Original Title".into(),
            subtitle: "".into(),
            authors: "Author One".into(),
            narrators: "Narrator One".into(),
            series: "".into(),
            genres: "Mystery".into(),
            published_year: "2022".into(),
            language: "en".into(),
            description: "Old desc".into(),
        };
        app.runtime_mut().update(move |s, _| {
            s.load_metadata_snapshot(snap);
            s.admin.meta_title = TextEdit::new("Edited Title");
        });
        app.settle();
        scroll_and_tap(&mut app, "admin-meta-review");
        app.key("admin-meta-confirm-panel");
        scroll_and_tap(&mut app, "admin-meta-cancel-confirm");
        assert!(!app.state().admin.meta_confirm_open);

        // Concurrent change preserves user draft and shows conflict banner.
        scroll_to_top(&mut app);
        app.runtime_mut().update(|s, _| {
            s.admin.meta_conflict = Some(MetadataSnapshot {
                item_id: "item-1".into(),
                updated_at: 999,
                title: "Server Concurrent Title".into(),
                authors: "Server Author".into(),
                ..Default::default()
            });
        });
        app.settle();
        app.key("admin-meta-conflict");
        assert_eq!(app.state().admin.meta_title.text, "Edited Title");
        scroll_and_tap(&mut app, "admin-meta-reload-server");
        assert_eq!(app.state().admin.meta_title.text, "Server Concurrent Title");

        // Applying a metadata update preserves local playback position while sync is disabled.
        app.runtime_mut().update(|s, _| {
            let mut updated = s.source_books["srv-1"][0].clone();
            updated.id = "item-1".into();
            updated.title = "Server Concurrent Title".into();
            updated.position = 0.0;
            updated.finished = false;
            s.apply_admin_item_update(
                "srv-1",
                updated,
                MetadataSnapshot {
                    item_id: "item-1".into(),
                    updated_at: 1000,
                    title: "Server Concurrent Title".into(),
                    ..Default::default()
                },
            );
        });
        let book = app.state().book("srv-1:item-1").unwrap();
        assert_eq!(book.title, "Server Concurrent Title");
        assert_eq!(book.position, 123.0);
        assert_eq!(book.last_listened_at, 42_000);

        // Interrupted upload persists across settings round-trip.
        app.runtime_mut().update(|s, _| {
            s.admin.upload_jobs.push(PersistedUploadJob {
                id: "up-1".into(),
                source_id: "srv-1".into(),
                library_id: "lib-1".into(),
                library_name: "QA Audiobooks".into(),
                folder_id: "fol-1".into(),
                folder_path: "/audiobooks/main".into(),
                title: "Staged Book".into(),
                author: "Author".into(),
                series: String::new(),
                files: vec![PersistedUploadFile {
                    name: "01.mp3".into(),
                    path: Some("/tmp/missing.mp3".into()),
                    uri: None,
                    mime: "audio/mpeg".into(),
                    size: 1024,
                }],
                status: UploadJobStatus::Uploading,
                error: None,
            });
        });
        let saved = app.state().snapshot_settings();
        let mut restored = State::default();
        restored.attach_prefs_for_test(Prefs::memory());
        restored.apply_storage(super::super::storage::Storage::default(), saved);
        assert_eq!(restored.admin.upload_jobs.len(), 1);
        assert_eq!(
            restored.admin.upload_jobs[0].status,
            UploadJobStatus::Interrupted
        );

        // Check German + Libraries tab + desktop layout + a11y guidelines.
        app.runtime_mut().update(|s, _| {
            s.language_mode = LanguageMode::German;
            s.set_admin_tab(AdminTab::Upload);
        });
        app.settle();
        app.key("admin-upload-recovery");
        app.assert_a11y_guidelines();

        app.runtime_mut()
            .update(|s, _| s.set_admin_tab(AdminTab::Libraries));
        app.settle();
        app.tap_key("admin-lib-delete-0");
        app.settle();
        app.key("admin-lib-delete-confirm");
        app.tap_key("admin-lib-delete-cancel");
        app.settle();
        app.assert_a11y_guidelines();
        // Desktop 1280x800 Light theme layout & accessibility check.
        let mut desktop_state = server_state(AdminPermissions {
            user_type: "root".into(),
            ..Default::default()
        });
        desktop_state.theme_mode = crate::state::ThemeMode::Light;
        let mut desktop = TestApp::new((1280.0, 800.0), desktop_state, spec().view);
        desktop.tap_key("Profile");
        desktop.settle();
        desktop.tap_key("src-admin-srv-1");
        desktop.settle();
        desktop
            .runtime_mut()
            .update(|s, _| s.set_admin_tab(AdminTab::Libraries));
        desktop.settle();
        desktop.key("admin-lib-create-section");
        desktop.assert_a11y_guidelines();

        // Sign-out clears permissions and leaves admin screen.
        app.runtime_mut().update(|s, tx| {
            s.request_sign_out("srv-1");
            s.confirm_account_action(tx);
        });
        app.settle();
        assert!(!app.state().can_manage_server("srv-1"));
        assert_ne!(
            app.state().nav.active_stack().current(),
            &Route::ServerAdmin("srv-1".into())
        );
    }

    #[test]
    fn live_admin_metadata_upload_library_permissions_and_second_client() {
        let Ok(server) = std::env::var("OPENAUDIBLE_TEST_SERVER") else {
            assert!(
                std::env::var("OPENAUDIBLE_REQUIRE_LIVE").is_err(),
                "OPENAUDIBLE_TEST_SERVER must be set when OPENAUDIBLE_REQUIRE_LIVE is set"
            );
            return;
        };
        let root_user = std::env::var("OA_QA_ROOT_USERNAME").expect("OA_QA_ROOT_USERNAME");
        let root_pass = std::env::var("OA_QA_ROOT_PASSWORD").expect("OA_QA_ROOT_PASSWORD");
        let user_name =
            std::env::var("OPENAUDIBLE_TEST_USERNAME").expect("OPENAUDIBLE_TEST_USERNAME");
        let user_pass =
            std::env::var("OPENAUDIBLE_TEST_PASSWORD").expect("OPENAUDIBLE_TEST_PASSWORD");
        let local_lib =
            std::env::var("OPENAUDIBLE_TEST_LIBRARY").expect("OPENAUDIBLE_TEST_LIBRARY");
        let run_dir = std::env::var("OA_QA_RUN_DIR").expect("OA_QA_RUN_DIR");

        pollster::block_on(async move {
            let anon = Client::new(&server).unwrap();
            let admin_acc = anon.login(&root_user, &root_pass).await.unwrap();
            let listener_acc = anon.login(&user_name, &user_pass).await.unwrap();
            assert!(admin_acc.permissions.is_admin());
            assert!(admin_acc.permissions.can_edit_metadata());
            assert!(admin_acc.permissions.can_upload());
            assert!(admin_acc.permissions.can_manage_libraries());
            assert!(!listener_acc.permissions.is_admin());
            assert!(!listener_acc.permissions.can_manage_any());

            let admin = Client::authorized(&admin_acc.session).unwrap();
            let listener = Client::authorized(&listener_acc.session).unwrap();

            // Prepare disposable host folder mapped to /audiobooks/disposable in QA container.
            let disp_host_dir = std::path::Path::new(&run_dir).join("library/disposable-live");
            std::fs::create_dir_all(&disp_host_dir).unwrap();

            // Find a real generated audio fixture.
            let audio_file = std::fs::read_dir(&local_lib)
                .unwrap()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.is_file() && p.extension().is_some_and(|e| e == "m4b" || e == "mp3"))
                .expect("qa fixture audio file");
            let audio_bytes = FileHandle::from_path(&audio_file).read().await.unwrap();

            // Denied access checks for listener account.
            let denied_create = listener
                .create_library("Should Fail", "/audiobooks/disposable-live", "audible")
                .await
                .unwrap_err();
            assert!(is_denied_error(&denied_create), "{denied_create}");

            // Admin creates disposable library, renames it, and inspects folders.
            let dirs = admin.fetch_server_directories("/audiobooks").await.unwrap();
            assert!(
                dirs.iter().any(|d| d.contains("disposable-live")),
                "{dirs:?}"
            );
            let created = admin
                .create_library(
                    "Disposable QA Admin",
                    "/audiobooks/disposable-live",
                    "audible",
                )
                .await
                .unwrap();
            let lib_id = created.id.clone();
            let folder_id = created.folders[0].id.clone();
            let renamed = admin
                .rename_library(&lib_id, "Disposable QA Renamed")
                .await
                .unwrap();
            assert_eq!(renamed.name, "Disposable QA Renamed");

            // Cancelled upload aborts and leaves library empty.
            let cancel = Arc::new(AtomicBool::new(true));
            let payload = UploadPayload {
                library_id: lib_id.clone(),
                folder_id: folder_id.clone(),
                title: "Live Uploaded Test Book".into(),
                author: "QA Upload Author".into(),
                series: "QA Upload Series #2".into(),
                files: vec![UploadFilePart {
                    name: audio_file
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    mime: "audio/mp4".into(),
                    bytes: audio_bytes.clone(),
                }],
            };
            let cancel_err = admin.upload_item(&payload, Some(cancel)).await.unwrap_err();
            assert!(is_cancelled_error(&cancel_err), "{cancel_err}");
            assert!(admin.fetch_library_items(&lib_id).await.unwrap().is_empty());

            // Listener cannot upload.
            let denied_upload = listener.upload_item(&payload, None).await.unwrap_err();
            assert!(is_denied_error(&denied_upload), "{denied_upload}");

            // Real upload + scan + second client readback.
            admin.upload_item(&payload, None).await.unwrap();
            admin.scan_server_library(&lib_id).await.unwrap();
            let mut items = Vec::new();
            for _ in 0..20 {
                items = listener.fetch_library_items(&lib_id).await.unwrap();
                if !items.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            assert_eq!(items.len(), 1, "listener second client sees uploaded item");
            let item_id = items[0].remote_id.clone().unwrap();

            // Metadata edit: denied for listener, preserved on failure, conflict detection, and second-client refresh.
            let snap1 = admin.fetch_item_metadata_snapshot(&item_id).await.unwrap();
            let mut bad_draft = snap1.clone();
            bad_draft.title = "".into();
            assert!(
                admin
                    .patch_item_metadata(&item_id, Some(snap1.updated_at), &bad_draft)
                    .await
                    .is_err()
            );

            let mut denied_draft = snap1.clone();
            denied_draft.title = "Listener Overwrite".into();
            let denied_patch = listener
                .patch_item_metadata(&item_id, None, &denied_draft)
                .await
                .unwrap_err();
            assert!(is_denied_error(&denied_patch), "{denied_patch}");

            // Concurrent edit moves updated_at forward.
            let mut concurrent_draft = snap1.clone();
            concurrent_draft.subtitle = "Client A Edit".into();
            let MetadataPatchOutcome::Updated {
                snapshot: snap2, ..
            } = admin
                .patch_item_metadata(&item_id, Some(snap1.updated_at), &concurrent_draft)
                .await
                .unwrap()
            else {
                panic!("first edit must succeed");
            };
            assert_ne!(snap2.updated_at, snap1.updated_at);

            // Stale edit detects conflict and preserves Client A Edit on server.
            let mut stale_draft = snap1.clone();
            stale_draft.title = "Stale Overwrite".into();
            let outcome = admin
                .patch_item_metadata(&item_id, Some(snap1.updated_at), &stale_draft)
                .await
                .unwrap();
            assert!(
                matches!(&outcome, MetadataPatchOutcome::Conflict(s) if s.subtitle == "Client A Edit")
            );

            // Up-to-date edit succeeds and second client refreshes to see it.
            let mut final_draft = snap2.clone();
            final_draft.title = "QA Admin Edited Title".into();
            final_draft.authors = "Edited Author".into();
            final_draft.published_year = "2025".into();
            final_draft.language = "de".into();
            let MetadataPatchOutcome::Updated { .. } = admin
                .patch_item_metadata(&item_id, Some(snap2.updated_at), &final_draft)
                .await
                .unwrap()
            else {
                panic!("up-to-date edit must succeed");
            };

            let listener_items = listener.fetch_library_items(&lib_id).await.unwrap();
            assert_eq!(listener_items[0].title, "QA Admin Edited Title");
            assert_eq!(listener_items[0].author, "Edited Author");
            assert_eq!(listener_items[0].year, "2025");
            assert_eq!(listener_items[0].language, "de");

            // Cleanup: listener denied delete, admin deletes item and disposable library.
            let denied_del = listener
                .delete_library_item(&item_id, true)
                .await
                .unwrap_err();
            assert!(is_denied_error(&denied_del), "{denied_del}");
            admin.delete_library_item(&item_id, true).await.unwrap();
            admin.delete_library(&lib_id).await.unwrap();
            let _ = std::fs::remove_dir_all(&disp_host_dir);
        });
    }
}
