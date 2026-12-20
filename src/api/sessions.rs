//! Audiobookshelf listening-session endpoints and pseudonymous device metadata.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, Error, JSON_LIMIT, PlaySession, Result};

const SUPPORTED_MIME_TYPES: &[&str] = &[
    "audio/mpeg",
    "audio/mp4",
    "audio/aac",
    "audio/ogg",
    "audio/wav",
    "audio/flac",
];

pub(crate) const PLAY_METHOD_DIRECT_PLAY: u8 = 0;
pub(crate) const PLAY_METHOD_LOCAL: u8 = 3;

/// Pseudonymous client identity sent with playback session requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub device_id: String,
    pub client_name: &'static str,
    pub client_version: &'static str,
    pub manufacturer: &'static str,
    pub model: &'static str,
    pub device_name: String,
}

impl DeviceInfo {
    /// Builds device metadata for a persisted pseudonymous `device_id`.
    pub fn for_device(device_id: impl Into<String>) -> Self {
        let model = platform_model();
        let id = device_id.into();
        let device_id = if id.trim().is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            id
        };
        Self {
            device_id,
            client_name: "OpenAudible",
            client_version: crate::updater::CURRENT_VERSION,
            manufacturer: "OpenAudible",
            model,
            device_name: format!("OpenAudible {model}"),
        }
    }

    /// Ephemeral identity for standalone API callers that do not pass persisted state.
    pub fn ephemeral() -> Self {
        Self::for_device(uuid::Uuid::new_v4().to_string())
    }
}

const fn platform_model() -> &'static str {
    if cfg!(target_arch = "wasm32") {
        "Web"
    } else if cfg!(target_os = "android") {
        "Android"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Desktop"
    }
}

/// Incremental listening update sent to `POST /api/session/:id/sync` and `/close`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionSyncPayload {
    pub current_time: f64,
    pub time_listened: f64,
    pub duration: f64,
}

/// Complete listening session sent to `POST /api/session/local` for offline reconciliation
/// and fallback recovery when an open server session is no longer in memory.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalSessionPayload {
    pub id: String,
    pub library_item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode_id: Option<String>,
    pub media_type: &'static str,
    pub duration: f64,
    pub play_method: u8,
    pub media_player: &'static str,
    pub device_info: DeviceInfo,
    pub start_time: f64,
    pub current_time: f64,
    pub time_listening: f64,
    pub started_at: u64,
    pub updated_at: u64,
}

/// Device info returned by Audiobookshelf's listening-session endpoints.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListeningSessionDevice {
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(default)]
    pub device_id: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(default)]
    pub client_name: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(default)]
    pub client_version: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
}

/// One listening session record returned by `GET /api/me/item/listening-sessions/:id`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListeningSessionRecord {
    #[cfg_attr(not(test), allow(dead_code))]
    pub id: String,
    #[serde(default)]
    pub updated_at: u64,
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub current_time: f64,
    #[cfg_attr(not(test), allow(dead_code))]
    #[serde(default)]
    pub time_listening: f64,
    #[serde(default)]
    pub device_info: Option<ListeningSessionDevice>,
}

impl Client {
    /// Opens a server playback session using the given pseudonymous [`DeviceInfo`].
    pub(crate) async fn start_play_session_for(
        &self,
        id: &str,
        device: &DeviceInfo,
    ) -> Result<PlaySession> {
        self.play_media_session(id, None, device).await
    }

    pub(crate) async fn play_media_session(
        &self,
        id: &str,
        episode: Option<&str>,
        device: &DeviceInfo,
    ) -> Result<PlaySession> {
        #[cfg(target_arch = "wasm32")]
        super::transport::enable_media().await?;
        let url = match episode {
            Some(ep) => self.url(&["api", "items", id, "play", ep]),
            None => self.url(&["api", "items", id, "play"]),
        };
        let body = json!({
            "deviceInfo": device,
            "mediaPlayer": "openaudible",
            "forceDirectPlay": true,
            "supportedMimeTypes": SUPPORTED_MIME_TYPES,
        });
        let mut play: PlaySession = self.json("POST", url, Some(body)).await?;
        if play.audio_tracks.is_empty() {
            return Err(Error::Message(
                "This audiobook has no playable audio tracks.".into(),
            ));
        }
        for track in &play.audio_tracks {
            self.stream(&track.content_url)?;
        }
        play.audio_tracks
            .sort_by(|a, b| a.start_offset.total_cmp(&b.start_offset));
        Ok(play)
    }

    /// Reports measured listening time and current position for an open server session.
    pub(crate) async fn sync_play_session(
        &self,
        session_id: &str,
        payload: &SessionSyncPayload,
    ) -> Result<()> {
        let url = self.url(&["api", "session", session_id, "sync"]);
        let body = serde_json::to_value(payload)
            .map_err(|error| Error::Message(format!("Invalid session payload: {error}")))?;
        self.bytes("POST", url, Some(body), JSON_LIMIT).await?;
        Ok(())
    }

    /// Closes an open server session, optionally flushing a final listening delta.
    pub(crate) async fn close_play_session(
        &self,
        session_id: &str,
        payload: Option<&SessionSyncPayload>,
    ) -> Result<()> {
        let url = self.url(&["api", "session", session_id, "close"]);
        let body: Option<Value> = payload
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| Error::Message(format!("Invalid session payload: {error}")))?;
        self.bytes("POST", url, body, JSON_LIMIT).await?;
        Ok(())
    }

    /// Reconciles an offline or unclosed listening session idempotently by session ID.
    pub(crate) async fn sync_local_session(&self, session: &LocalSessionPayload) -> Result<()> {
        let url = self.url(&["api", "session", "local"]);
        let body = serde_json::to_value(session)
            .map_err(|error| Error::Message(format!("Invalid local session payload: {error}")))?;
        self.bytes("POST", url, Some(body), JSON_LIMIT).await?;
        Ok(())
    }

    /// Reads listening sessions recorded by the server for one library item.
    pub(crate) async fn fetch_item_listening_sessions(
        &self,
        id: &str,
    ) -> Result<Vec<ListeningSessionRecord>> {
        #[derive(Deserialize)]
        struct Sessions {
            sessions: Vec<ListeningSessionRecord>,
        }
        let mut url = self.url(&["api", "me", "item", "listening-sessions", id]);
        url.query_pairs_mut().append_pair("itemsPerPage", "50");
        let result: Sessions = self.json("GET", url, None).await?;
        Ok(result.sessions)
    }
}
