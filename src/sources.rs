use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::local::{GroupingMode, LocalSourceConfig, ScannedBook};
use crate::model::{Book, Chapter, UserContext};

/// How a server source authenticated so reconnect can offer the matching sign-in flow.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum ServerAuthKind {
    #[default]
    Password,
    ApiKey,
    Oidc,
}

/// Where an audiobook or configured source originates.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum SourceKind {
    Local,
    Server,
    #[default]
    Demo,
}

/// Persistent configuration for a single Audiobookshelf server source.
/// Authentication tokens are never stored here; they live in `Credentials::system()`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ServerSourceConfig {
    pub id: String,
    pub name: String,
    pub server: String,
    pub username: String,
    #[serde(default)]
    pub library_id: Option<String>,
    #[serde(default)]
    pub library_name: Option<String>,
    #[serde(default = "default_book_media_type")]
    pub media_type: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub auth_kind: ServerAuthKind,
    #[serde(default)]
    pub user_context: Option<UserContext>,
}

fn default_true() -> bool {
    true
}

fn default_book_media_type() -> String {
    "book".into()
}

impl ServerSourceConfig {
    /// Credential key used in `Credentials::system()` for this server's `AuthSession`.
    pub fn credential_key(&self) -> String {
        server_credential_key(&self.id)
    }
}

/// Canonical storage and credential namespace (`dev.rune.openaudible`), preserved across
/// 0.1.15 upgrades and rollbacks. The Android/Hobel application package ID remains
/// `dev.rune.app_open_audible` (`Hobel.toml`, `AndroidManifest.xml`).
pub const STORAGE_APP_ID: &str = "dev.rune.openaudible";

/// Credential key for a server source ID.
pub fn server_credential_key(id: &str) -> String {
    format!("{STORAGE_APP_ID}.server.{id}")
}

/// Runtime loading/ready/error status for one configured source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SourceStatus {
    #[default]
    Idle,
    Loading,
    Listing {
        folders: usize,
        files: usize,
    },
    Enriching {
        completed: usize,
        total: usize,
    },
    Ready {
        count: usize,
    },
    Error(String),
}

impl SourceStatus {
    pub fn summary(&self) -> String {
        match self {
            Self::Idle => crate::t!("settings.source_ready").into(),
            Self::Loading => crate::t!("settings.source_syncing").into(),
            Self::Listing { folders, files } => crate::tf!(
                "settings.source_listing",
                "folders" => folders,
                "files" => files,
            ),
            Self::Enriching { completed, total } => crate::tf!(
                "settings.source_enriching",
                "completed" => completed,
                "total" => total,
            ),
            Self::Ready { count } => crate::tp!("count.audiobooks", *count),
            Self::Error(msg) => msg.clone(),
        }
    }

    pub fn summary_for(&self, media_type: &str) -> String {
        match self {
            Self::Ready { count } if media_type == "podcast" => {
                crate::tp!("count.episodes", *count)
            }
            _ => self.summary(),
        }
    }

    pub fn is_active_scan(&self) -> bool {
        matches!(
            self,
            Self::Loading | Self::Listing { .. } | Self::Enriching { .. }
        )
    }

    /// Fraction `0.0..=1.0` for determinate enrichment progress, or `None` while listing/connecting.
    pub fn progress_ratio(&self) -> Option<f32> {
        match *self {
            Self::Enriching { completed, total } if total > 0 => {
                Some((completed as f32 / total as f32).clamp(0.0, 1.0))
            }
            _ => None,
        }
    }
}

/// Unified runtime descriptor of a configured local folder or Audiobookshelf server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibrarySource {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    pub detail: String,
    pub enabled: bool,
    pub status: SourceStatus,
    pub grouping: Option<GroupingMode>,
    pub library_name: Option<String>,
    pub username: Option<String>,
    pub media_type: String,
}

/// Local playback progress persisted in `Prefs` for local-folder audiobooks.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LocalProgress {
    pub position: f64,
    pub finished: bool,
    pub updated_at: u64,
    #[serde(default)]
    pub ebook_location: Option<String>,
    #[serde(default)]
    pub ebook_progress: f64,
    #[serde(default)]
    pub last_read_at: u64,
}

/// Convert a scanned local audiobook into a unified catalog `Book` with persisted progress.
pub fn book_from_scanned(
    scanned: &ScannedBook,
    source_name: &str,
    progress: Option<&LocalProgress>,
) -> Book {
    let duration = scanned.duration.max(0.0);
    let chapters: Vec<Chapter> = scanned
        .chapters
        .iter()
        .map(|ch| Chapter {
            id: ch.id,
            start: ch.start,
            end: ch.end,
            title: ch.title.clone(),
        })
        .collect();
    let ebook_only = scanned.tracks.is_empty() && scanned.ebook.is_some();
    let (position, finished, ebook_location, ebook_progress, last_read_at) = match progress {
        Some(p) => {
            let pos = if duration > 0.0 {
                p.position.clamp(0.0, duration)
            } else {
                p.position.max(0.0)
            };
            let fin = if ebook_only {
                p.finished
            } else {
                p.finished || crate::model::reached_end(pos, duration)
            };
            (
                pos,
                fin,
                p.ebook_location.clone(),
                p.ebook_progress.clamp(0.0, 1.0),
                p.last_read_at,
            )
        }
        None => (0.0, false, None, 0.0, 0),
    };
    let ebook_file = scanned.ebook.as_ref().map(|eb| crate::model::EbookFile {
        ino: None,
        format: eb.format.clone(),
        filename: eb.filename.clone(),
        size: eb.file_size.unwrap_or(0),
    });
    let ebook_format = ebook_file.as_ref().map(|ef| ef.format.clone());
    Book {
        id: scanned.id.clone(),
        source_id: scanned.source_id.clone(),
        source_name: source_name.to_owned(),
        source_kind: SourceKind::Local,
        remote_id: None,
        episode_id: None,
        title: scanned.title.clone(),
        author: scanned.author.clone(),
        narrator: scanned.narrator.clone(),
        authors: Vec::new(),
        narrators: Vec::new(),
        description: scanned.description.clone(),
        series: scanned.series.clone(),
        series_entries: Vec::new(),
        genres: scanned.genres.clone(),
        year: scanned.year.clone(),
        language: scanned.language.clone(),
        duration,
        has_cover: scanned.cover_path.is_some() || scanned.has_embedded_cover,
        chapter_count: chapters.len(),
        chapters,
        position,
        finished,
        added_at: scanned.added_at,
        ebook_only,
        last_listened_at: progress.map_or(0, |p| p.updated_at),
        ebook_format,
        ebook_file,
        ebook_location,
        ebook_progress,
        last_read_at,
    }
}

/// Namespace a remote Audiobookshelf book so two servers or a server + local folder never collide.
pub fn tag_server_book(mut book: Book, source_id: &str, source_name: &str) -> Book {
    let raw_id = book.remote_id.clone().unwrap_or_else(|| book.id.clone());
    book.id = match &book.episode_id {
        Some(ep) => format!("{source_id}:{raw_id}:{ep}"),
        None => format!("{source_id}:{raw_id}"),
    };
    book.source_id = source_id.to_owned();
    book.source_name = source_name.to_owned();
    book.source_kind = SourceKind::Server;
    book.remote_id = Some(raw_id);
    book
}

/// Build the unified list of configured sources for display in Settings and Onboarding.
pub fn build_source_list(
    local_sources: &[LocalSourceConfig],
    server_sources: &[ServerSourceConfig],
    statuses: &HashMap<String, SourceStatus>,
) -> Vec<LibrarySource> {
    let mut out = Vec::with_capacity(local_sources.len() + server_sources.len());
    for local in local_sources {
        out.push(LibrarySource {
            id: local.id.clone(),
            name: local.name.clone(),
            kind: SourceKind::Local,
            detail: local.path.clone(),
            enabled: local.enabled,
            status: statuses
                .get(&local.id)
                .cloned()
                .unwrap_or(SourceStatus::Idle),
            grouping: Some(local.grouping),
            library_name: None,
            username: None,
            media_type: "book".into(),
        });
    }
    for srv in server_sources {
        out.push(LibrarySource {
            id: srv.id.clone(),
            name: srv.name.clone(),
            kind: SourceKind::Server,
            detail: srv.server.clone(),
            enabled: srv.enabled,
            status: statuses.get(&srv.id).cloned().unwrap_or(SourceStatus::Idle),
            grouping: None,
            library_name: srv.library_name.clone(),
            username: Some(srv.username.clone()),
            media_type: srv.media_type.clone(),
        });
    }
    out
}

/// Generate a friendly display name for a folder path or URI.
pub fn default_folder_name(path_or_name: &str) -> String {
    let trimmed = path_or_name.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return "Local Audiobooks".into();
    }
    Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| trimmed.to_owned())
}

/// Generate a friendly display name for a server URL.
pub fn default_server_name(server_url: &str) -> String {
    url::Url::parse(server_url.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "Audiobookshelf".into())
}

/// Stable identifier key for a `GroupingMode`.
pub fn grouping_key(mode: GroupingMode) -> &'static str {
    match mode {
        GroupingMode::Auto => "Auto",
        GroupingMode::PerFile => "Per File",
        GroupingMode::PerDirectory => "Per Folder",
    }
}

/// Human-readable label for a `GroupingMode`.
pub fn grouping_label(mode: GroupingMode) -> &'static str {
    match mode {
        GroupingMode::Auto => crate::t!("grouping.auto"),
        GroupingMode::PerFile => crate::t!("grouping.per_file"),
        GroupingMode::PerDirectory => crate::t!("grouping.per_folder"),
    }
}

/// Short description for a `GroupingMode`.
pub fn grouping_hint(mode: GroupingMode) -> &'static str {
    match mode {
        GroupingMode::Auto => crate::t!("grouping.auto_hint"),
        GroupingMode::PerFile => crate::t!("grouping.per_file_hint"),
        GroupingMode::PerDirectory => crate::t!("grouping.per_folder_hint"),
    }
}

/// Allocate the next unique source ID with the given prefix (`"local"` or `"srv"`).
pub fn next_source_id(prefix: &str, existing: impl Iterator<Item = String>) -> String {
    let existing: Vec<String> = existing.collect();
    loop {
        let candidate = format!("{prefix}-{}", uuid::Uuid::new_v4());
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
}
