use hobel::{FileDialogOptions, FolderHandle, TextEdit, Tx};

use super::State;
use super::sources::{
    ServerCatalog, fetch_library_content, fetch_server_catalog, library_supported, list_libraries,
    login_and_list_libraries,
};
use super::storage::background;
use crate::api::{Account, Error};
use crate::local::{
    GroupingMode, LocalSourceConfig, ScanProgress, scan_directory, scan_directory_progressive,
    scan_folder_handle, scan_folder_progressive,
};
use crate::model::{AppTab, AuthSession, Library};
use crate::sources::{
    ServerAuthKind, ServerSourceConfig, SourceStatus, default_folder_name, default_server_name,
    next_source_id,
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
    Libraries,
    SubscribePodcast,
    Ready,
}

/// What confirming a library choice does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryPurpose {
    /// Add each picked library of a newly signed-in account as its own source.
    NewServer,
    /// The source's remembered library is gone after signing in again; pick its replacement.
    Reconnect(String),
    /// Point an existing source at another library of its account.
    Switch(String),
}

/// The book libraries an account offers, with the user's picks. Holds the session only until the
/// choice is confirmed or abandoned.
pub struct LibraryChoice {
    pub purpose: LibraryPurpose,
    pub name: String,
    pub libraries: Vec<Library>,
    /// Libraries of this account that already are sources; they cannot be picked again.
    pub taken: Vec<bool>,
    pub selected: Vec<bool>,
    /// Name of the remembered library that the server no longer offers.
    pub missing: Option<String>,
    session: AuthSession,
    auth_kind: ServerAuthKind,
}

impl LibraryChoice {
    /// Several libraries may be picked at once (a new account); otherwise exactly one.
    pub fn multiple(&self) -> bool {
        self.purpose == LibraryPurpose::NewServer
    }

    pub fn picked(&self) -> Vec<Library> {
        self.libraries
            .iter()
            .zip(&self.selected)
            .filter(|(_, on)| **on)
            .map(|(library, _)| library.clone())
            .collect()
    }
}

/// A source action that waits for the user's confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountAction {
    /// Forget the account's credentials but keep the source and its unsent work.
    SignOut,
    /// Delete the source and everything stored for it on this device.
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountConfirm {
    pub source_id: String,
    pub action: AccountAction,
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
    pub api_key: TextEdit,
    pub use_key: bool,
    pub server_status: Option<crate::api::oidc::ServerStatus>,
    pub status_checking: bool,
    pub status_seq: u64,
    pub status_probe_url: String,
    pub status_probe_due: Option<f64>,
    pub(super) oidc: Option<super::oidc::OidcPending>,
    pub seq: u64,
    /// The server source being signed in again, when the form edits an existing connection.
    pub reconnect: Option<String>,
    pub libraries: Option<LibraryChoice>,
    pub account_confirm: Option<AccountConfirm>,
}

impl OnboardingState {
    pub fn oidc_pending(&self) -> bool {
        self.oidc.is_some()
    }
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
            use_key: false,
            password: TextEdit::new("").secure(),
            api_key: TextEdit::new("").secure(),
            server_status: None,
            status_checking: false,
            status_seq: 0,
            status_probe_url: String::new(),
            status_probe_due: None,
            oidc: None,
            seq: 0,
            reconnect: None,
            libraries: None,
            account_confirm: None,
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
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            id: "srv-1".into(),
            name: "Home ABS".into(),
            server: "https://books.example.com".into(),
            username: "listener".into(),
            library_id: Some("lib-1".into()),
            library_name: Some("Audiobooks".into()),
            media_type: "book".into(),
            enabled: true,
        }];
        self.source_statuses
            .insert("local-1".into(), SourceStatus::Ready { count: 14 });
        self.source_statuses
            .insert("srv-1".into(), SourceStatus::Ready { count: 45 });
    }

    pub fn open_onboarding_welcome(&mut self) {
        self.drop_pending_onboarding();
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::Welcome;
        self.onboarding.return_to_app = self.has_configured_sources() || self.demo_mode;
        self.onboarding.reconnect = None;
    }

    pub fn open_add_local_wizard(&mut self, return_to_app: bool) {
        self.drop_pending_onboarding();
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::AddLocal;
        self.onboarding.return_to_app = return_to_app;
        self.onboarding.reconnect = None;
        self.onboarding.account_confirm = None;
        self.onboarding.local_name = TextEdit::new("");
        self.onboarding.local_path = TextEdit::new("");
        self.onboarding.local_grouping = GroupingMode::Auto;
    }

    pub fn open_add_server_wizard(&mut self, return_to_app: bool) {
        self.drop_pending_onboarding();
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::AddServer;
        self.onboarding.return_to_app = return_to_app;
        self.onboarding.reconnect = None;
        self.onboarding.account_confirm = None;
        self.onboarding.server_name = TextEdit::new("");
        self.onboarding.server_url = TextEdit::new(crate::api::dev_server());
        self.onboarding.username = TextEdit::new(crate::api::dev_username());
        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        self.onboarding.server_status = None;
        self.onboarding.status_probe_url.clear();
        self.onboarding.status_probe_due = Some(0.0);
    }

    /// Opens the server form for an existing source so the same account can sign in again
    /// without creating a second source.
    pub fn begin_reconnect(&mut self, source_id: &str) {
        let Some(config) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .cloned()
        else {
            return;
        };
        self.drop_pending_onboarding();
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::AddServer;
        self.onboarding.return_to_app = true;
        self.onboarding.account_confirm = None;
        self.onboarding.reconnect = Some(config.id);
        self.onboarding.server_name = TextEdit::new(config.name);
        self.onboarding.server_url = TextEdit::new(config.server);
        self.onboarding.username = TextEdit::new(config.username);
        self.onboarding.use_key = config.auth_kind == ServerAuthKind::ApiKey;
        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        self.onboarding.server_status = None;
        self.onboarding.status_probe_url.clear();
        self.onboarding.status_probe_due = Some(0.0);
    }

    pub fn close_onboarding(&mut self) {
        if self.has_configured_sources() || self.demo_mode {
            self.drop_pending_onboarding();
            self.onboarding.open = false;
            self.onboarding.reconnect = None;
        }
    }

    pub fn onboarding_back(&mut self) {
        let step = self.onboarding.step;
        let choice = self
            .onboarding
            .libraries
            .as_ref()
            .map(|c| c.purpose.clone());
        self.drop_pending_onboarding();
        if step == OnboardingStep::Libraries {
            if matches!(
                choice,
                Some(LibraryPurpose::NewServer | LibraryPurpose::Reconnect(_))
            ) {
                self.onboarding.step = OnboardingStep::AddServer;
            } else {
                self.onboarding.open = false;
            }
            return;
        }
        if self.onboarding.return_to_app && step != OnboardingStep::Ready {
            self.onboarding.open = false;
            self.onboarding.reconnect = None;
            return;
        }
        match step {
            OnboardingStep::AddLocal | OnboardingStep::AddServer | OnboardingStep::Libraries => {
                self.onboarding.step = if self.has_configured_sources() {
                    OnboardingStep::Ready
                } else {
                    OnboardingStep::Welcome
                };
            }
            OnboardingStep::SubscribePodcast => {
                self.onboarding.step = OnboardingStep::Ready;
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

    /// Starts an async onboarding request and returns the token its completion must present to
    /// `attempt_is_current`.
    pub(super) fn begin_attempt(&mut self) -> (u64, u64) {
        self.onboarding.seq += 1;
        (self.onboarding.seq, self.connection_seq)
    }

    /// A late result may change state only if nothing replaced, cancelled or closed its request
    /// and the library was not reset (demo, removal) in the meantime.
    pub(super) fn attempt_is_current(&self, attempt: (u64, u64), step: OnboardingStep) -> bool {
        let o = &self.onboarding;
        o.open && o.busy && o.step == step && o.seq == attempt.0 && self.connection_seq == attempt.1
    }

    /// Cancels whatever request the wizard still waits for and releases what it prepared for it
    /// (picked folder, signed-in session).
    pub(super) fn drop_pending_onboarding(&mut self) {
        let o = &mut self.onboarding;
        if let Some(pending) = o.oidc.take() {
            pending.cancel();
        }
        o.seq += 1;
        o.status_seq += 1;
        o.busy = false;
        o.status_checking = false;
        o.status_probe_due = None;
        o.status_msg = None;
        o.error = None;
        o.picked_folder = None;
        o.use_key = false;
        o.password = TextEdit::new("").secure();
        o.api_key = TextEdit::new("").secure();
        o.libraries = None;
    }

    pub fn set_local_grouping(&mut self, grouping: GroupingMode) {
        self.onboarding.local_grouping = grouping;
    }

    pub fn browse_local_folder(&mut self, tx: &mut Tx) {
        let mut opts = FileDialogOptions::new();
        opts.title = crate::t!("onboarding.choose_folder").into();
        let seq = self.onboarding.seq;
        tx.pick_folder(
            opts,
            move |s: &mut State, folder: Option<FolderHandle>, tx| {
                let Some(folder) = folder else {
                    return;
                };
                if s.onboarding.seq != seq
                    || !s.onboarding.open
                    || s.onboarding.step != OnboardingStep::AddLocal
                {
                    return;
                }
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
            },
        );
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

        let (attempt, conn_seq) = self.begin_attempt();
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("toast.scanning_audiobooks").into());
        if !background("add-local", async move {
            let sid_cb = source_id.clone();
            let cfg_cb = config.clone();
            let folder_cb = use_handle.clone();
            let handle_cb = handle.clone();
            let path_cb = config.path.clone();
            let mut on_progress = move |progress: ScanProgress| match progress {
                ScanProgress::Listing { folders, files } => {
                    let msg = crate::tf!(
                        "settings.source_listing",
                        "folders" => folders,
                        "files" => files,
                    );
                    handle_cb.update_if(move |state, _| {
                        if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::AddLocal)
                        {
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
                        if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::AddLocal)
                        {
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
                    let path_inner = path_cb.clone();
                    handle_cb.update_if(move |state, _| {
                        if state.connection_seq != conn_seq
                            || !state
                                .local_sources
                                .iter()
                                .any(|s| s.id == sid_inner && s.path == path_inner)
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
            let path = config.path.clone();
            handle.update_if(move |state, _| {
                if let Err(err) = res {
                    if state.attempt_is_current((attempt, conn_seq), OnboardingStep::AddLocal) {
                        state.onboarding.busy = false;
                        state.onboarding.status_msg = None;
                        state.onboarding.error = Some(err);
                        return true;
                    }
                    if state.connection_seq == conn_seq
                        && state
                            .local_sources
                            .iter()
                            .any(|s| s.id == source_id && s.path == path)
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
                    && state
                        .local_sources
                        .iter()
                        .any(|s| s.id == source_id && s.path == path)
                {
                    state.source_statuses.insert(
                        source_id.clone(),
                        SourceStatus::Ready { count: books.len() },
                    );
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

    pub fn switch_login_method(&mut self) {
        if self.onboarding.busy {
            return;
        }
        self.onboarding.use_key = !self.onboarding.use_key;
        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        self.onboarding.error = None;
    }

    pub fn submit_server_source(&mut self, tx: &mut Tx) {
        if self.onboarding.busy {
            return;
        }
        let server = self.onboarding.server_url.text.trim().to_owned();
        let use_key = self.onboarding.use_key;
        let username = (!use_key).then(|| self.onboarding.username.text.trim().to_owned());
        let secret = if use_key {
            self.onboarding.api_key.text.trim().to_owned()
        } else {
            self.onboarding.password.text.clone()
        };
        let typed_name = self.onboarding.server_name.text.trim().to_owned();
        if server.is_empty() || username.as_ref().is_some_and(String::is_empty) || secret.is_empty()
        {
            self.onboarding.error = Some(
                if use_key {
                    crate::t!("toast.enter_api_key_fields")
                } else {
                    crate::t!("toast.enter_server_fields")
                }
                .into(),
            );
            return;
        }
        let password = secret;
        let reconnect = self.onboarding.reconnect.clone();
        let remembered_library = match &reconnect {
            Some(id) => match self.server_sources.iter().find(|s| &s.id == id) {
                Some(config) => Some(config.library_id.clone()),
                None => {
                    self.onboarding.error = Some(crate::t!("settings.account_gone").into());
                    return;
                }
            },
            None => None,
        };
        let name = if typed_name.is_empty() {
            default_server_name(&server)
        } else {
            typed_name
        };
        let Some(handle) = self.handle.clone() else {
            self.onboarding.error = Some(crate::t!("toast.server_requires_app").into());
            return;
        };
        let (attempt, conn_seq) = self.begin_attempt();
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("toast.contacting_server").into());
        if !background("add-server", async move {
            let result = sign_in(server, username, password, remembered_library).await;
            handle.update_if(move |state, tx| {
                if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer) {
                    return false;
                }
                tx.instant();
                state.onboarding.busy = false;
                state.onboarding.status_msg = None;
                match result {
                    Ok(done) => state.finish_sign_in(name, reconnect, done, tx),
                    Err(err) => state.onboarding.error = Some(err.to_string()),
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

    pub(super) fn finish_sign_in(
        &mut self,
        name: String,
        reconnect: Option<String>,
        done: SignIn,
        tx: &mut Tx,
    ) {
        let session = match &done {
            SignIn::Done(catalog) => &catalog.account.session,
            SignIn::Pick { session, .. } => session,
        };
        if let Some(id) = &reconnect
            && !self.reconnect_target_matches(id, session)
        {
            return;
        }
        match (reconnect, done) {
            (Some(id), SignIn::Done(catalog)) => {
                self.finish_existing_source(&id, catalog, false, tx);
            }
            (
                Some(id),
                SignIn::Pick {
                    session,
                    auth_kind,
                    libraries,
                },
            ) => {
                self.offer_libraries(
                    LibraryPurpose::Reconnect(id),
                    name,
                    session,
                    auth_kind,
                    libraries,
                );
            }
            (None, SignIn::Done(catalog)) => {
                if self.library_taken(&catalog.account.session, &catalog.library.id, None) {
                    self.onboarding.error = Some(crate::t!("settings.libraries_all_taken").into());
                    return;
                }
                self.add_server_libraries(name, vec![catalog], tx);
            }
            (
                None,
                SignIn::Pick {
                    session,
                    auth_kind,
                    libraries,
                },
            ) => {
                self.offer_libraries(
                    LibraryPurpose::NewServer,
                    name,
                    session,
                    auth_kind,
                    libraries,
                );
            }
        }
    }

    /// A returning sign-in may only refresh the account the source was made for; any other
    /// identity has to be added as a new source.
    fn reconnect_target_matches(&mut self, id: &str, session: &AuthSession) -> bool {
        let message = match self.server_sources.iter().find(|s| s.id == id) {
            None => crate::t!("settings.account_gone"),
            Some(config) if !same_account(config, session) => {
                crate::t!("settings.account_changed")
            }
            Some(_) => return true,
        };
        self.onboarding.error = Some(message.into());
        false
    }

    fn library_taken(&self, session: &AuthSession, library_id: &str, except: Option<&str>) -> bool {
        self.server_sources.iter().any(|s| {
            Some(s.id.as_str()) != except
                && s.library_id.as_deref() == Some(library_id)
                && same_account(s, session)
        })
    }

    pub(super) fn offer_libraries(
        &mut self,
        purpose: LibraryPurpose,
        name: String,
        session: AuthSession,
        auth_kind: ServerAuthKind,
        libraries: Vec<Library>,
    ) {
        let existing = match &purpose {
            LibraryPurpose::NewServer => None,
            LibraryPurpose::Reconnect(id) | LibraryPurpose::Switch(id) => Some(id.clone()),
        };
        let taken: Vec<bool> = libraries
            .iter()
            .map(|library| {
                !library_supported(&library.media_type)
                    || self.library_taken(&session, &library.id, existing.as_deref())
            })
            .collect();
        if existing.is_none() && taken.iter().all(|t| *t) {
            self.onboarding.error = Some(crate::t!("settings.libraries_all_taken").into());
            return;
        }
        let current = existing
            .as_deref()
            .and_then(|id| self.server_sources.iter().find(|s| s.id == id))
            .and_then(|config| config.library_id.clone().zip(config.library_name.clone()));
        let missing = current
            .as_ref()
            .filter(|(id, _)| !libraries.iter().any(|library| &library.id == id))
            .map(|(_, name)| name.clone());
        let selected = libraries
            .iter()
            .map(|library| {
                matches!(purpose, LibraryPurpose::Switch(_))
                    && current.as_ref().is_some_and(|(id, _)| *id == library.id)
            })
            .collect();
        self.onboarding.error = None;
        self.onboarding.step = OnboardingStep::Libraries;
        self.onboarding.libraries = Some(LibraryChoice {
            purpose,
            name,
            libraries,
            taken,
            selected,
            missing,
            session,
            auth_kind,
        });
    }

    /// Marks or unmarks one offered library; single-choice offers keep exactly that one.
    pub fn toggle_library(&mut self, index: usize) {
        if self.onboarding.busy {
            return;
        }
        let Some(choice) = self.onboarding.libraries.as_mut() else {
            return;
        };
        if choice.taken.get(index).copied().unwrap_or(true) {
            return;
        }
        if choice.multiple() {
            choice.selected[index] = !choice.selected[index];
        } else {
            choice.selected.iter_mut().for_each(|on| *on = false);
            choice.selected[index] = true;
        }
    }

    pub fn confirm_libraries(&mut self, tx: &mut Tx) {
        if self.onboarding.busy {
            return;
        }
        let Some(choice) = &self.onboarding.libraries else {
            return;
        };
        let picked = choice.picked();
        if picked.is_empty() {
            return;
        }
        let session = choice.session.clone();
        let auth_kind = choice.auth_kind;
        let purpose = choice.purpose.clone();
        let name = choice.name.clone();
        let Some(handle) = self.handle.clone() else {
            self.onboarding.error = Some(crate::t!("toast.server_requires_app").into());
            return;
        };
        let (attempt, conn_seq) = self.begin_attempt();
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("toast.contacting_server").into());
        if !background("pick-libraries", async move {
            let result = fetch_picked(session, auth_kind, picked).await;
            let _ = handle.update_if(move |state, tx| {
                if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::Libraries) {
                    return false;
                }
                tx.instant();
                state.onboarding.busy = false;
                state.onboarding.status_msg = None;
                match result {
                    Ok(items) => state.finish_library_choice(purpose, name, items, tx),
                    Err(err) => state.onboarding.error = Some(err.to_string()),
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

    fn finish_library_choice(
        &mut self,
        purpose: LibraryPurpose,
        name: String,
        items: Vec<ServerCatalog>,
        tx: &mut Tx,
    ) {
        let switched = matches!(purpose, LibraryPurpose::Switch(_));
        match purpose {
            LibraryPurpose::NewServer => self.add_server_libraries(name, items, tx),
            LibraryPurpose::Reconnect(id) | LibraryPurpose::Switch(id) => {
                let Some(catalog) = items.into_iter().next() else {
                    return;
                };
                self.finish_existing_source(&id, catalog, switched, tx);
            }
        }
    }

    /// Adds one source per picked library of a newly signed-in account.
    fn add_server_libraries(&mut self, name: String, items: Vec<ServerCatalog>, tx: &mut Tx) {
        let all_podcasts =
            !items.is_empty() && items.iter().all(|c| c.library.media_type == "podcast");
        let several = items.len() > 1;
        let mut count = 0;
        for catalog in items {
            count += catalog.books.len();
            let source_name = if several {
                format!("{name} · {}", catalog.library.name)
            } else {
                name.clone()
            };
            let id = self.add_server_source_from_fetched(source_name, catalog);
            self.on_server_catalog_refreshed(&id, tx);
        }
        self.onboarding.libraries = None;
        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        self.onboarding.server_name = TextEdit::new("");
        self.onboarding.error = None;
        let books_label = if all_podcasts {
            crate::tp!("count.episodes", count)
        } else {
            crate::tp!("count.audiobooks", count)
        };
        self.toast(
            crate::tf!("toast.connected_source", "name" => name, "books" => books_label),
            tx,
        );
        if self.onboarding.return_to_app {
            self.onboarding.open = false;
        } else {
            self.onboarding.step = OnboardingStep::Ready;
        }
    }

    /// Re-authorizes or re-points an existing source: its id, retained records and unsent work
    /// stay, and only its outstanding uploads retry.
    fn finish_existing_source(
        &mut self,
        id: &str,
        catalog: ServerCatalog,
        switched: bool,
        tx: &mut Tx,
    ) {
        let Some(name) = self
            .server_sources
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.name.clone())
        else {
            self.onboarding.error = Some(crate::t!("settings.account_gone").into());
            return;
        };
        let library_name = catalog.library.name.clone();
        self.apply_server_catalog(id, catalog);
        self.flush_progress();
        self.flush_bookmarks();
        self.on_server_catalog_refreshed(id, tx);
        self.onboarding.libraries = None;
        self.onboarding.reconnect = None;
        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        self.onboarding.error = None;
        self.onboarding.open = false;
        self.toast(
            if switched {
                crate::tf!("toast.library_changed", "name" => name, "library" => library_name)
            } else {
                crate::tf!("toast.reconnected_source", "name" => name)
            },
            tx,
        );
    }

    /// Lists the libraries of a signed-in server source so the user can point it at another.
    pub fn begin_switch_library(&mut self, source_id: &str) {
        let Some(config) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .cloned()
        else {
            return;
        };
        let Some(session) = self.server_sessions.get(source_id).cloned() else {
            self.begin_reconnect(source_id);
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.drop_pending_onboarding();
        self.onboarding.open = true;
        self.onboarding.step = OnboardingStep::Libraries;
        self.onboarding.return_to_app = true;
        self.onboarding.reconnect = None;
        self.onboarding.account_confirm = None;
        let (attempt, conn_seq) = self.begin_attempt();
        self.onboarding.busy = true;
        self.onboarding.status_msg = Some(crate::t!("settings.libraries_loading").into());
        if !background("list-libraries", async move {
            let result = list_libraries(session.clone()).await;
            handle.update_if(move |state, _| {
                if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::Libraries) {
                    return false;
                }
                state.onboarding.busy = false;
                state.onboarding.status_msg = None;
                match result {
                    Ok(libraries) => state.offer_libraries(
                        LibraryPurpose::Switch(config.id),
                        config.name,
                        session,
                        config.auth_kind,
                        libraries,
                    ),
                    Err(err) => state.onboarding.error = Some(err.to_string()),
                }
                true
            });
        }) {
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some(crate::t!("toast.sync_start_error").into());
        }
    }

    pub fn request_remove(&mut self, source_id: &str) {
        self.request_account_action(source_id, AccountAction::Remove);
    }

    pub fn request_sign_out(&mut self, source_id: &str) {
        self.request_account_action(source_id, AccountAction::SignOut);
    }

    /// Whether the source waits for the user to confirm its permanent removal.
    pub fn confirming_remove(&self, source_id: &str) -> bool {
        self.confirming(source_id, AccountAction::Remove)
    }

    /// Whether the source waits for the user to confirm signing out.
    pub fn confirming_sign_out(&self, source_id: &str) -> bool {
        self.confirming(source_id, AccountAction::SignOut)
    }

    fn confirming(&self, source_id: &str, action: AccountAction) -> bool {
        self.onboarding
            .account_confirm
            .as_ref()
            .is_some_and(|c| c.source_id == source_id && c.action == action)
    }

    fn request_account_action(&mut self, source_id: &str, action: AccountAction) {
        let known = self.local_sources.iter().any(|s| s.id == source_id)
            || self.server_sources.iter().any(|s| s.id == source_id);
        if known {
            self.onboarding.account_confirm = Some(AccountConfirm {
                source_id: source_id.to_owned(),
                action,
            });
        }
    }

    pub fn cancel_account_action(&mut self) {
        self.onboarding.account_confirm = None;
    }

    /// Runs the confirmed sign-out or removal. Removal is permanent; sign-out keeps the source,
    /// its retained records and its unsent work.
    pub fn confirm_account_action(&mut self, tx: &mut Tx) {
        let Some(confirm) = self.onboarding.account_confirm.take() else {
            return;
        };
        match confirm.action {
            AccountAction::SignOut => self.sign_out_source(&confirm.source_id, tx),
            AccountAction::Remove => self.remove_source(&confirm.source_id, tx),
        }
    }

    fn sign_out_source(&mut self, source_id: &str, tx: &mut Tx) {
        let Some(name) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
        else {
            return;
        };
        self.expire_server_session(source_id);
        self.toast(crate::tf!("toast.signed_out_source", "name" => name), tx);
    }
}

/// What a sign-in found: the libraries to choose from, or the one library that was already
/// decided (the only one offered, or the one a reconnecting source remembers) with its books.
pub(super) enum SignIn {
    Pick {
        session: AuthSession,
        auth_kind: ServerAuthKind,
        libraries: Vec<Library>,
    },
    Done(ServerCatalog),
}

/// `remembered` is `Some` when an existing source signs in again; it holds that source's library.
async fn sign_in(
    server: String,
    username: Option<String>,
    password: String,
    remembered: Option<Option<String>>,
) -> Result<SignIn, Error> {
    let (account, libraries) = login_and_list_libraries(server, username, password).await?;
    sign_in_from_account(account, libraries, remembered).await
}

pub(super) async fn sign_in_from_account(
    account: Account,
    mut libraries: Vec<Library>,
    remembered: Option<Option<String>>,
) -> Result<SignIn, Error> {
    let decided = match remembered {
        Some(Some(id)) => libraries
            .iter()
            .position(|library| library.id == id && library_supported(&library.media_type)),
        _ => (libraries.len() == 1 && library_supported(&libraries[0].media_type)).then_some(0),
    };
    match decided {
        Some(index) => {
            let library = libraries.swap_remove(index);
            let (books, podcasts) = fetch_library_content(&account.session, &library).await?;
            Ok(SignIn::Done(ServerCatalog {
                account,
                library,
                books,
                podcasts,
            }))
        }
        None => Ok(SignIn::Pick {
            session: account.session,
            auth_kind: account.auth_kind,
            libraries,
        }),
    }
}

async fn fetch_picked(
    session: AuthSession,
    auth_kind: ServerAuthKind,
    picked: Vec<Library>,
) -> Result<Vec<ServerCatalog>, Error> {
    let mut items = Vec::with_capacity(picked.len());
    for library in picked {
        items.push(fetch_server_catalog(session.clone(), Some(library.id), auth_kind).await?);
    }
    Ok(items)
}

fn same_server_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a.trim()), url::Url::parse(b.trim())) {
        (Ok(ua), Ok(ub)) => {
            ua.origin() == ub.origin()
                && ua.path().trim_end_matches('/') == ub.path().trim_end_matches('/')
        }
        _ => a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/'),
    }
}
fn same_account(config: &ServerSourceConfig, session: &AuthSession) -> bool {
    same_server_origin(&config.server, &session.server)
        && config.username.eq_ignore_ascii_case(&session.username)
}

#[cfg(test)]
mod tests {
    use hobel::test::TestApp;

    use super::*;
    use crate::sources::SourceKind;

    fn session(server: &str, username: &str) -> AuthSession {
        AuthSession {
            refresh_token: None,
            server: server.into(),
            username: username.into(),
            token: "token".into(),
            is_admin: false,
        }
    }

    fn library(id: &str, name: &str) -> Library {
        Library {
            id: id.into(),
            name: name.into(),
            media_type: "book".into(),
            folders: Vec::new(),
        }
    }

    #[test]
    fn switching_credentials_drops_the_secret_and_podcasts_can_be_selected() {
        let mut s = State::default();
        s.open_add_server_wizard(false);
        s.onboarding.password = TextEdit::new("private").secure();
        s.switch_login_method();
        assert!(s.onboarding.use_key && s.onboarding.password.text.is_empty());
        let mut podcast = library("p", "Podcasts");
        podcast.media_type = "podcast".into();
        let mut unknown = library("u", "Other");
        unknown.media_type = "video".into();
        s.offer_libraries(
            LibraryPurpose::NewServer,
            "QA".into(),
            session("https://example.org", "listener"),
            ServerAuthKind::Password,
            vec![podcast, library("a", "Books"), unknown],
        );
        s.toggle_library(0);
        s.toggle_library(1);
        s.toggle_library(2);
        let picked = s.onboarding.libraries.as_ref().unwrap().picked();
        assert_eq!(
            picked.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            ["p", "a"]
        );
    }

    fn server_source(id: &str, library_id: &str) -> ServerSourceConfig {
        ServerSourceConfig {
            id: id.into(),
            name: "Home".into(),
            server: "https://books.example.com".into(),
            username: "listener".into(),
            library_id: Some(library_id.into()),
            library_name: Some("Books".into()),
            media_type: "book".into(),
            enabled: true,
            auth_kind: ServerAuthKind::Password,
            user_context: None,
        }
    }

    fn state_with_server() -> State {
        let mut state = State::default();
        state.server_sources.push(server_source("srv-1", "lib-a"));
        state.server_sessions.insert(
            "srv-1".into(),
            session("https://books.example.com", "listener"),
        );
        state.demo_mode = false;
        state.onboarding.open = false;
        state
    }

    #[test]
    fn leaving_the_wizard_cancels_the_pending_request_for_good() {
        let mut state = State::default();
        state.onboarding.step = OnboardingStep::AddServer;
        let first = state.begin_attempt();
        state.onboarding.busy = true;
        assert!(state.attempt_is_current(first, OnboardingStep::AddServer));

        state.onboarding_back();
        assert!(!state.onboarding.busy);
        assert!(!state.attempt_is_current(first, OnboardingStep::AddServer));

        state.open_add_server_wizard(false);
        let second = state.begin_attempt();
        state.onboarding.busy = true;
        assert!(!state.attempt_is_current(first, OnboardingStep::AddServer));
        assert!(state.attempt_is_current(second, OnboardingStep::AddServer));

        state.use_demo();
        assert!(!state.attempt_is_current(second, OnboardingStep::AddServer));
    }

    #[test]
    fn closing_or_restarting_drops_the_signed_in_libraries() {
        let mut state = state_with_server();
        state.offer_libraries(
            LibraryPurpose::NewServer,
            "Home".into(),
            session("https://other.example.com", "someone"),
            ServerAuthKind::Password,
            vec![library("a", "Books"), library("b", "Kids Audiobooks")],
        );
        assert!(state.onboarding.libraries.is_some());
        state.onboarding_back();
        assert!(state.onboarding.libraries.is_none());
        assert_eq!(state.onboarding.step, OnboardingStep::AddServer);
    }

    #[test]
    fn libraries_are_chosen_explicitly_in_either_order() {
        for order in [["kids", "books"], ["books", "kids"]] {
            let mut state = State::default();
            let offered = order
                .iter()
                .map(|id| {
                    library(
                        id,
                        if *id == "kids" {
                            "Kids Audiobooks"
                        } else {
                            "Books"
                        },
                    )
                })
                .collect();
            state.offer_libraries(
                LibraryPurpose::NewServer,
                "Home".into(),
                session("https://books.example.com", "listener"),
                ServerAuthKind::Password,
                offered,
            );
            let choice = state.onboarding.libraries.as_ref().unwrap();
            assert!(choice.picked().is_empty(), "nothing is chosen for the user");

            let books = order.iter().position(|id| *id == "books").unwrap();
            state.toggle_library(books);
            let picked = state.onboarding.libraries.as_ref().unwrap().picked();
            assert_eq!(picked.len(), 1);
            assert_eq!(picked[0].id, "books");

            let kids = 1 - books;
            state.toggle_library(kids);
            assert_eq!(
                state.onboarding.libraries.as_ref().unwrap().picked().len(),
                2
            );
            state.toggle_library(books);
            let picked = state.onboarding.libraries.as_ref().unwrap().picked();
            assert_eq!(picked.len(), 1);
            assert_eq!(picked[0].id, "kids");
        }
    }

    #[test]
    fn a_library_that_already_is_a_source_cannot_be_added_twice() {
        let mut state = state_with_server();
        let account = session("https://books.example.com/", "Listener");
        state.offer_libraries(
            LibraryPurpose::NewServer,
            "Home".into(),
            account.clone(),
            ServerAuthKind::Password,
            vec![
                library("lib-a", "Books"),
                library("lib-b", "Kids Audiobooks"),
            ],
        );
        let choice = state.onboarding.libraries.as_ref().unwrap();
        assert_eq!(choice.taken, [true, false]);
        state.toggle_library(0);
        assert!(
            state
                .onboarding
                .libraries
                .as_ref()
                .unwrap()
                .picked()
                .is_empty()
        );

        state.onboarding.libraries = None;
        state.onboarding.error = None;
        state.offer_libraries(
            LibraryPurpose::NewServer,
            "Home".into(),
            account,
            ServerAuthKind::Password,
            vec![library("lib-a", "Books")],
        );
        assert!(state.onboarding.libraries.is_none(), "nothing left to add");
        assert!(state.onboarding.error.is_some());
    }

    #[test]
    fn a_vanished_library_is_replaced_only_by_an_explicit_pick() {
        let mut state = state_with_server();
        state.offer_libraries(
            LibraryPurpose::Reconnect("srv-1".into()),
            "Home".into(),
            session("https://books.example.com", "listener"),
            ServerAuthKind::Password,
            vec![library("lib-b", "Kids Audiobooks")],
        );
        let choice = state.onboarding.libraries.as_ref().unwrap();
        assert_eq!(choice.missing.as_deref(), Some("Books"));
        assert!(choice.picked().is_empty());
        assert_eq!(state.server_sources[0].library_id.as_deref(), Some("lib-a"));
    }

    #[test]
    fn reconnecting_accepts_only_the_same_account() {
        let mut state = state_with_server();
        assert!(
            state.reconnect_target_matches(
                "srv-1",
                &session("https://books.example.com/", "Listener")
            )
        );
        assert!(state.onboarding.error.is_none());
        assert!(!state.reconnect_target_matches(
            "srv-1",
            &session("https://books.example.com", "someone-else")
        ));
        assert!(state.onboarding.error.is_some());
        assert!(!state.reconnect_target_matches("srv-9", &session("https://a", "b")));
    }

    #[test]
    fn begin_reconnect_edits_the_existing_source_instead_of_adding_one() {
        let mut state = state_with_server();
        state.begin_reconnect("srv-1");
        assert_eq!(state.onboarding.step, OnboardingStep::AddServer);
        assert_eq!(state.onboarding.reconnect.as_deref(), Some("srv-1"));
        assert_eq!(state.onboarding.username.text, "listener");
        assert_eq!(
            state.onboarding.server_url.text,
            "https://books.example.com"
        );
        state.onboarding_back();
        assert!(!state.onboarding.open);
        assert!(state.onboarding.reconnect.is_none());
        assert_eq!(state.server_sources.len(), 1);
    }

    #[test]
    fn sign_out_keeps_the_source_and_removal_needs_confirmation() {
        let mut state = state_with_server();
        let mut book = crate::model::demo_books().remove(0);
        book.id = "srv-1:item".into();
        book.source_id = "srv-1".into();
        book.source_kind = SourceKind::Server;
        state.source_books.insert("srv-1".into(), vec![book]);
        let mut app = TestApp::phone(state, crate::spec().view);

        app.runtime_mut().update(|s, tx| {
            s.request_remove("srv-1");
            assert!(s.confirming_remove("srv-1"));
            s.cancel_account_action();
            s.confirm_account_action(tx);
        });
        assert_eq!(
            app.state().server_sources.len(),
            1,
            "cancelling keeps the source"
        );
        assert!(app.state().server_sessions.contains_key("srv-1"));

        app.runtime_mut().update(|s, tx| {
            s.request_sign_out("srv-1");
            s.confirm_account_action(tx);
        });
        let state = app.state();
        assert_eq!(state.server_sources.len(), 1, "signing out is not removal");
        assert!(!state.server_sessions.contains_key("srv-1"));
        assert!(state.source_books.contains_key("srv-1"));
        assert!(matches!(
            state.source_statuses["srv-1"],
            SourceStatus::Error(_)
        ));

        app.runtime_mut().update(|s, tx| {
            s.request_remove("srv-1");
            s.confirm_account_action(tx);
        });
        assert!(app.state().server_sources.is_empty());
    }

    #[test]
    fn unsent_listening_updates_survive_sign_out_and_are_counted_for_removal() {
        let mut state = state_with_server();
        let mut book = crate::model::demo_books().remove(0);
        book.id = "srv-1:item".into();
        book.source_id = "srv-1".into();
        book.source_kind = SourceKind::Server;
        book.position = 30.0;
        state.books = std::sync::Arc::new(vec![book.clone()]);
        state.rebuild_book_index();
        state.player.load_demo(book, 0.0, false);
        state.player.seek(49.0);
        state.sync_progress(1.0, true);
        state.on_close();
        assert_eq!(state.unsent_positions("srv-1"), 1);
        assert_eq!(state.unsent_positions("srv-2"), 0);

        let mut app = TestApp::phone(state, crate::spec().view);
        app.runtime_mut().update(|s, tx| {
            s.request_sign_out("srv-1");
            s.confirm_account_action(tx);
        });
        assert_eq!(app.state().unsent_positions("srv-1"), 1);
        app.runtime_mut().update(|s, tx| {
            s.request_remove("srv-1");
            s.confirm_account_action(tx);
        });
        assert_eq!(app.state().unsent_positions("srv-1"), 0);
    }

    #[test]
    fn the_library_picker_marks_choices_and_enables_confirm_only_with_a_pick() {
        let mut state = State::default();
        state.onboarding.step = OnboardingStep::Libraries;
        state.offer_libraries(
            LibraryPurpose::NewServer,
            "Home".into(),
            session("https://books.example.com", "listener"),
            ServerAuthKind::Password,
            vec![
                library("kids", "Kids Audiobooks"),
                library("books", "Books"),
            ],
        );
        let mut app = TestApp::phone(state, crate::spec().view);
        app.settle();
        assert!(app.find_key("library-confirm").is_some());
        app.assert_a11y_guidelines();
        app.tap_key("library-books");
        app.settle();
        let picked = app.state().onboarding.libraries.as_ref().unwrap().picked();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, "books");
    }
}
