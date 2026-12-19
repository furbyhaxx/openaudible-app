use hobel::{FileDialogOptions, FolderHandle, TextEdit, Tx};

use super::sources::login_and_fetch_catalog;
use super::storage::background;
use super::State;
use crate::local::{
    GroupingMode, LocalSourceConfig, ScanProgress, scan_directory, scan_directory_progressive,
    scan_folder_handle, scan_folder_progressive,
};
use crate::model::AppTab;
use crate::sources::{
    ServerSourceConfig, SourceStatus, default_folder_name, default_server_name, next_source_id,
};

fn request_local_audio_permission() {
    #[cfg(target_os = "android")]
    {
        use hobel::android::permissions::{PermissionStatus, query, request};
        const READ_MEDIA_AUDIO: &str = "android.permission.READ_MEDIA_AUDIO";
        const READ_EXTERNAL_STORAGE: &str = "android.permission.READ_EXTERNAL_STORAGE";
        if query(READ_MEDIA_AUDIO) == PermissionStatus::Undetermined {
            request(READ_MEDIA_AUDIO, |_| {});
        } else if query(READ_EXTERNAL_STORAGE) == PermissionStatus::Undetermined {
            request(READ_EXTERNAL_STORAGE, |_| {});
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnboardingStep {
    #[default]
    Welcome,
    AddLocal,
    AddServer,
    Ready,
}

pub struct OnboardingState {
    pub open: bool,
    pub step: OnboardingStep,
    pub return_to_app: bool,
    pub busy: bool,
    pub status_msg: Option<String>,
    pub error: Option<String>,
    pub local_name: TextEdit,
    pub local_path: TextEdit,
    pub local_grouping: GroupingMode,
    pub picked_folder: Option<FolderHandle>,
    pub server_name: TextEdit,
    pub server_url: TextEdit,
    pub username: TextEdit,
    pub password: TextEdit,
    pub seq: u64,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            open: true,
            step: OnboardingStep::Welcome,
            return_to_app: false,
            busy: false,
            status_msg: None,
            error: None,
            local_name: TextEdit::new(""),
            local_path: TextEdit::new(""),
            local_grouping: GroupingMode::Auto,
            picked_folder: None,
            server_name: TextEdit::new(""),
            server_url: TextEdit::new(crate::api::dev_server()),
            username: TextEdit::new(crate::api::dev_username()),
            password: TextEdit::new("").secure(),
            seq: 0,
        }
    }
}

impl State {
    pub(super) fn apply_onboarding_scene(&mut self, scene: &str) -> bool {
        match scene {
            "onboarding-welcome" => {
                self.onboarding = OnboardingState::default();
                self.onboarding.step = OnboardingStep::Welcome;
                true
            }
            "onboarding-local" => {
                self.onboarding = OnboardingState::default();
                self.onboarding.step = OnboardingStep::AddLocal;
                self.onboarding.local_path = TextEdit::new("/media/audiobooks/Sci-Fi");
                self.onboarding.local_name = TextEdit::new("Sci-Fi Collection");
                true
            }
            "onboarding-server" => {
                self.onboarding = OnboardingState::default();
                self.onboarding.step = OnboardingStep::AddServer;
                true
            }
            "onboarding-ready" => {
                self.seed_sample_sources();
                self.onboarding = OnboardingState::default();
                self.onboarding.open = true;
                self.onboarding.step = OnboardingStep::Ready;
                true
            }
            "sources-settings" => {
                self.use_demo();
                self.seed_sample_sources();
                self.demo_mode = false;
                self.onboarding.open = false;
                self.select_tab(AppTab::Settings);
                true
            }
            _ => false,
        }
    }

    fn seed_sample_sources(&mut self) {
        self.local_sources = vec![LocalSourceConfig {
            id: "local-1".into(),
            name: "Local Audiobooks".into(),
            path: "/storage/Audiobooks".into(),
            grouping: GroupingMode::Auto,
            enabled: true,
        }];
        self.server_sources = vec![ServerSourceConfig {
            id: "srv-1".into(),
            name: "Home ABS".into(),
            server: "https://books.example.com".into(),
            username: "listener".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("Audiobooks".into()),
            enabled: true,
        }];
        self.source_statuses
            .insert("local-1".into(), SourceStatus::Ready { count: 14 });
        self.source_statuses
            .insert("srv-1".into(), SourceStatus::Ready { count: 45 });
    }

    pub fn open_onboarding_welcome(&mut self) {
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::Welcome;
        self.onboarding.return_to_app = self.has_configured_sources() || self.demo_mode;
        self.onboarding.busy = false;
        self.onboarding.error = None;
        self.onboarding.status_msg = None;
    }

    pub fn open_add_local_wizard(&mut self, return_to_app: bool) {
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::AddLocal;
        self.onboarding.return_to_app = return_to_app;
        self.onboarding.busy = false;
        self.onboarding.error = None;
        self.onboarding.status_msg = None;
        self.onboarding.local_name = TextEdit::new("");
        self.onboarding.local_path = TextEdit::new("");
        self.onboarding.local_grouping = GroupingMode::Auto;
        self.onboarding.picked_folder = None;
    }

    pub fn open_add_server_wizard(&mut self, return_to_app: bool) {
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::AddServer;
        self.onboarding.return_to_app = return_to_app;
        self.onboarding.busy = false;
        self.onboarding.error = None;
        self.onboarding.status_msg = None;
        self.onboarding.server_name = TextEdit::new("");
        self.onboarding.server_url = TextEdit::new(crate::api::dev_server());
        self.onboarding.username = TextEdit::new(crate::api::dev_username());
        self.onboarding.password = TextEdit::new("").secure();
    }

    pub fn close_onboarding(&mut self) {
        if self.has_configured_sources() || self.demo_mode {
            self.onboarding.open = false;
            self.onboarding.busy = false;
            self.onboarding.error = None;
        }
    }

    pub fn onboarding_back(&mut self) {
        self.onboarding.busy = false;
        self.onboarding.error = None;
        self.onboarding.status_msg = None;
        if self.onboarding.return_to_app && self.onboarding.step != OnboardingStep::Ready {
            self.onboarding.open = false;
            return;
        }
        match self.onboarding.step {
            OnboardingStep::AddLocal | OnboardingStep::AddServer => {
                self.onboarding.step = if self.has_configured_sources() {
                    OnboardingStep::Ready
                } else {
                    OnboardingStep::Welcome
                };
            }
            OnboardingStep::Ready => {
                self.onboarding.step = OnboardingStep::Welcome;
            }
            OnboardingStep::Welcome => {
                if self.has_configured_sources() || self.demo_mode {
                    self.onboarding.open = false;
                }
            }
        }
    }

    pub fn set_local_grouping(&mut self, grouping: GroupingMode) {
        self.onboarding.local_grouping = grouping;
    }

    pub fn browse_local_folder(&mut self, tx: &mut Tx) {
        let mut opts = FileDialogOptions::new();
        opts.title = crate::t!("onboarding.choose_folder").into();
        tx.pick_folder(opts, |s: &mut State, folder: Option<FolderHandle>, tx| {
            let Some(folder) = folder else {
                return;
            };
            let display = folder
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| folder.uri().map(str::to_owned))
                .unwrap_or_else(|| folder.name().to_owned());
            if s.onboarding.local_name.text.trim().is_empty() {
                let name = if !folder.name().is_empty() {
                    folder.name().to_owned()
                } else {
                    default_folder_name(&display)
                };
                s.onboarding.local_name = TextEdit::new(name);
            }
            s.onboarding.local_path = TextEdit::new(display);
            s.onboarding.picked_folder = Some(folder);
            s.onboarding.error = None;
            s.toast(crate::t!("toast.folder_selected"), tx);
        });
    }

    pub fn submit_local_source(&mut self, tx: &mut Tx) {
        if self.onboarding.busy {
            return;
        }
        let raw_path = self.onboarding.local_path.text.trim().to_owned();
        let picked = self.onboarding.picked_folder.clone();
        if raw_path.is_empty() && picked.is_none() {
            self.onboarding.error = Some(crate::t!("toast.choose_folder_error").into());
            return;
        }
        if !raw_path.is_empty() && !raw_path.starts_with("content://") && picked.is_none() {
            request_local_audio_permission();
        }
        let path_for_config = if !raw_path.is_empty() {
            raw_path
        } else if let Some(ref folder) = picked {
            folder
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| folder.uri().map(str::to_owned))
                .unwrap_or_else(|| folder.name().to_owned())
        } else {
            String::new()
        };
        let typed_name = self.onboarding.local_name.text.trim().to_owned();
        let name = if typed_name.is_empty() {
            picked
                .as_ref()
                .map(|f| f.name().to_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| default_folder_name(&path_for_config))
        } else {
            typed_name
        };
        let grouping = self.onboarding.local_grouping;
        let source_id = next_source_id("local", self.local_sources.iter().map(|s| s.id.clone()));
        let config = LocalSourceConfig {
            id: source_id.clone(),
            name: name.clone(),
            path: path_for_config,
            grouping,
            enabled: true,
        };
        // Only use picked handle if its path/uri still matches what is in the input field.
        let use_handle = picked.filter(|f| {
            let expected = f
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| f.uri().map(str::to_owned))
                .unwrap_or_else(|| f.name().to_owned());
            expected == config.path
        });

        let Some(handle) = self.handle.clone() else {
            let res = match &use_handle {
                Some(folder) => scan_folder_handle(&source_id, folder, grouping),
                None => scan_directory(&config),
            };
            self.finish_local_submit(config, use_handle, res, tx);
            return;
        };

        self.onboarding.seq += 1;
        let attempt = self.onboarding.seq;
        let conn_seq = self.connection_seq;
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("toast.scanning_audiobooks").into());
        if !background("add-local", async move {
            let sid_cb = source_id.clone();
            let cfg_cb = config.clone();
            let folder_cb = use_handle.clone();
            let handle_cb = handle.clone();
            let mut on_progress = move |progress: ScanProgress| match progress {
                ScanProgress::Listing { folders, files } => {
                    let msg = crate::tf!(
                        "settings.source_listing",
                        "folders" => folders,
                        "files" => files,
                    );
                    handle_cb.update_if(move |state, _| {
                        if state.onboarding.seq != attempt {
                            return false;
                        }
                        state.onboarding.status_msg = Some(msg);
                        true
                    });
                }
                ScanProgress::Indexed { books } => {
                    let cfg_install = cfg_cb.clone();
                    let folder_install = folder_cb.clone();
                    handle_cb.update_if(move |state, tx| {
                        if state.onboarding.seq != attempt {
                            return false;
                        }
                        state.finish_local_quick_index(cfg_install, folder_install, books, tx);
                        true
                    });
                }
                ScanProgress::Enriched {
                    completed,
                    total,
                    batch,
                } => {
                    let sid_inner = sid_cb.clone();
                    handle_cb.update_if(move |state, _| {
                        if state.connection_seq != conn_seq
                            || !state.local_sources.iter().any(|s| s.id == sid_inner)
                        {
                            return false;
                        }
                        state.apply_local_enrichment(&sid_inner, batch, completed, total);
                        true
                    });
                }
            };
            let res = match &use_handle {
                Some(folder) => {
                    scan_folder_progressive(&source_id, folder, grouping, &mut on_progress)
                }
                None => scan_directory_progressive(&config, &mut on_progress),
            };
            handle.update_if(move |state, _| {
                if let Err(err) = res {
                    if state.onboarding.seq == attempt && state.onboarding.busy {
                        state.onboarding.busy = false;
                        state.onboarding.status_msg = None;
                        state.onboarding.error = Some(err);
                        return true;
                    }
                    if state.connection_seq == conn_seq
                        && state.local_sources.iter().any(|s| s.id == source_id)
                    {
                        state
                            .source_statuses
                            .insert(source_id.clone(), SourceStatus::Error(err));
                        return true;
                    }
                    return false;
                }
                if state.connection_seq == conn_seq
                    && let Ok(books) = res
                    && state.local_sources.iter().any(|s| s.id == source_id)
                {
                    state
                        .source_statuses
                        .insert(source_id.clone(), SourceStatus::Ready { count: books.len() });
                    state.save_library_db();
                    return true;
                }
                false
            });
        }) {
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some(crate::t!("toast.scan_start_error").into());
        }
    }

    fn finish_local_quick_index(
        &mut self,
        config: LocalSourceConfig,
        folder: Option<FolderHandle>,
        books: Vec<crate::local::ScannedBook>,
        tx: &mut Tx,
    ) {
        self.onboarding.busy = false;
        self.onboarding.status_msg = None;
        if books.is_empty() {
            self.onboarding.error = Some(crate::t!("toast.no_books_in_folder").into());
            return;
        }
        let total = books.len();
        let id = config.id.clone();
        let name = config.name.clone();
        if let Some(existing) = self.local_sources.iter_mut().find(|s| s.id == id) {
            *existing = config;
        } else {
            self.local_sources.push(config);
        }
        if let Some(handle) = folder {
            self.folder_handles.insert(id.clone(), handle);
        }
        self.install_local_index(
            &id,
            books,
            SourceStatus::Enriching {
                completed: 0,
                total,
            },
        );
        self.demo_mode = false;
        self.save_preferences();
        self.onboarding.error = None;
        self.onboarding.local_name = TextEdit::new("");
        self.onboarding.local_path = TextEdit::new("");
        self.onboarding.picked_folder = None;
        let books_label = crate::tp!("count.audiobooks", total);
        self.toast(
            crate::tf!("toast.added_source", "name" => name, "books" => books_label),
            tx,
        );
        if self.onboarding.return_to_app {
            self.onboarding.open = false;
        } else {
            self.onboarding.step = OnboardingStep::Ready;
        }
    }

    fn finish_local_submit(
        &mut self,
        config: LocalSourceConfig,
        folder: Option<FolderHandle>,
        result: Result<Vec<crate::local::ScannedBook>, String>,
        tx: &mut Tx,
    ) {
        self.onboarding.busy = false;
        self.onboarding.status_msg = None;
        match result {
            Ok(books) if books.is_empty() => {
                self.onboarding.error = Some(crate::t!("toast.no_books_in_folder").into());
            }
            Ok(books) => {
                let count = books.len();
                let name = config.name.clone();
                self.install_local_source(config, books, folder);
                self.onboarding.error = None;
                self.onboarding.local_name = TextEdit::new("");
                self.onboarding.local_path = TextEdit::new("");
                self.onboarding.picked_folder = None;
                let books_label = crate::tp!("count.audiobooks", count);
                self.toast(
                    crate::tf!("toast.added_source", "name" => name, "books" => books_label),
                    tx,
                );
                if self.onboarding.return_to_app {
                    self.onboarding.open = false;
                } else {
                    self.onboarding.step = OnboardingStep::Ready;
                }
            }
            Err(err) => {
                self.onboarding.error = Some(err);
            }
        }
    }

    pub fn submit_server_source(&mut self, tx: &mut Tx) {
        if self.onboarding.busy {
            return;
        }
        let server = self.onboarding.server_url.text.trim().to_owned();
        let username = self.onboarding.username.text.trim().to_owned();
        let password = self.onboarding.password.text.clone();
        let typed_name = self.onboarding.server_name.text.trim().to_owned();
        if server.is_empty() || username.is_empty() || password.is_empty() {
            self.onboarding.error = Some(crate::t!("toast.enter_server_fields").into());
            return;
        }
        let name = if typed_name.is_empty() {
            default_server_name(&server)
        } else {
            typed_name
        };
        let Some(handle) = self.handle.clone() else {
            self.onboarding.error = Some(crate::t!("toast.server_requires_app").into());
            return;
        };
        self.onboarding.seq += 1;
        let attempt = self.onboarding.seq;
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("toast.contacting_server").into());
        if !background("add-server", async move {
            let result = login_and_fetch_catalog(server, username, password).await;
            handle.update_if(move |state, tx| {
                if state.onboarding.seq != attempt {
                    return false;
                }
                tx.instant();
                state.onboarding.busy = false;
                state.onboarding.status_msg = None;
                match result {
                    Ok((account, library, books)) => {
                        let count = books.len();
                        state.onboarding.password = TextEdit::new("").secure();
                        state.onboarding.server_name = TextEdit::new("");
                        state.add_server_source_from_catalog(
                            name.clone(),
                            account,
                            library,
                            books,
                        );
                        state.onboarding.error = None;
                        let books_label = crate::tp!("count.audiobooks", count);
                        state.toast(
                            crate::tf!("toast.connected_source", "name" => name, "books" => books_label),
                            tx,
                        );
                        if state.onboarding.return_to_app {
                            state.onboarding.open = false;
                        } else {
                            state.onboarding.step = OnboardingStep::Ready;
                        }
                    }
                    Err(err) => {
                        state.onboarding.error = Some(err.to_string());
                    }
                }
                true
            });
        }) {
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some("Could not start the sign-in request.".into());
            self.toast("Could not start the sign-in request", tx);
        }
    }
}
