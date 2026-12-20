use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::Url;

use crate::model::{
    AuthSession, Book, Chapter, Contributor, Library, SeriesEntry, fold_text, people,
};
use crate::{model::UserContext, sources::ServerAuthKind};
pub mod oidc;
use crate::sources::SourceKind;

#[cfg(not(target_arch = "wasm32"))]
#[path = "api_native.rs"]
mod transport;
#[cfg(target_arch = "wasm32")]
#[path = "api_web.rs"]
mod transport;

pub mod admin;
pub mod events;
mod shares;

pub use shares::{
    ItemRssFeed, ItemShareInfo, PublicShare, PublicSharePlayback, RssFeedPlayback, ShareExpiry,
    parse_public_share_target, parse_rss_feed_xml, parse_rss_target, sanitize_slug,
    url_has_no_secret,
};
pub(crate) use shares::{fetch_public_bytes, fetch_public_share, fetch_rss_feed};
struct RawResponse {
    status: u16,
    share_cookie: Option<String>,
    bytes: Vec<u8>,
}

impl RawResponse {
    fn checked(self) -> Result<Vec<u8>> {
        if (200..300).contains(&self.status) {
            Ok(self.bytes)
        } else {
            Err(status_error(self.status))
        }
    }
}

async fn json_request(
    method: &str,
    url: Url,
    token: Option<&str>,
    cookie: Option<&str>,
    body: Option<String>,
    limit: usize,
) -> Result<RawResponse> {
    let content_type = body.as_ref().map(|_| "application/json");
    transport::request_raw(
        method,
        url,
        token,
        cookie,
        content_type,
        body.unwrap_or_default().into_bytes(),
        limit,
        12,
        None,
    )
    .await
}

mod podcasts;
pub use podcasts::*;
pub mod remote_lists;
pub mod sessions;
#[cfg(target_arch = "wasm32")]
pub(crate) async fn ensure_browser_media() -> Result<()> {
    transport::enable_media().await
}
mod bookmarks;
mod search;
pub use bookmarks::ServerBookmark;

const JSON_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const COVER_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum Error {
    Http(u16),
    Offline,
    InvalidAddress,
    InvalidResponse,
    Message(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Http(401 | 403) => crate::t!("error.credentials"),
            Self::Http(404) => crate::t!("error.not_found"),
            Self::Http(status) => {
                return f.write_str(&crate::tf!("error.http", "status" => status));
            }
            Self::Offline if cfg!(target_arch = "wasm32") => crate::t!("error.cors"),
            Self::Offline => crate::t!("error.connection"),
            Self::InvalidAddress => crate::t!("error.address"),
            Self::InvalidResponse => crate::t!("error.response"),
            Self::Message(message) => message,
        })
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

type Result<T> = std::result::Result<T, Error>;

/// The Audiobookshelf dev server debug builds suggest at sign-in (see `scripts/dev-library.sh`).
/// Release builds suggest nothing.
pub fn dev_server() -> &'static str {
    if !cfg!(debug_assertions) {
        ""
    } else if cfg!(target_os = "android") {
        "http://10.0.2.2:13378"
    } else {
        "http://127.0.0.1:13378"
    }
}

/// The dev server account debug builds suggest; empty in release builds.
pub fn dev_username() -> &'static str {
    if cfg!(debug_assertions) { "dev" } else { "" }
}

#[derive(Clone)]
pub struct Client {
    base: Url,
    token: Option<String>,
}

pub struct Account {
    pub session: AuthSession,
    pub context: UserContext,
    pub auth_kind: ServerAuthKind,
    pub permissions: admin::AdminPermissions,
    pub capabilities: UserCapabilities,
    pub bookmarks: Vec<ServerBookmark>,
    progress: HashMap<(String, Option<String>), Progress>,
}

impl Account {
    pub fn apply_progress(&self, book: &mut Book) {
        let lookup = book.remote_id.as_ref().unwrap_or(&book.id);
        if let Some(progress) = self
            .progress
            .get(&(lookup.clone(), book.episode_id.clone()))
        {
            book.position = progress.current_time.clamp(0.0, book.duration);
            if book.ebook_only {
                book.finished = progress.is_finished;
            } else {
                book.finished =
                    progress.is_finished || crate::model::reached_end(book.position, book.duration);
            }
            book.last_listened_at = progress.last_update;
            book.ebook_location.clone_from(&progress.ebook_location);
            book.ebook_progress = progress.ebook_progress.clamp(0.0, 1.0);
            if progress.ebook_progress > 0.0 || progress.ebook_location.is_some() {
                book.last_read_at = progress.last_update;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(session: AuthSession, bookmarks: Vec<ServerBookmark>) -> Self {
        Self {
            context: UserContext {
                download: true,
                guest: false,
            },
            auth_kind: ServerAuthKind::Password,
            capabilities: UserCapabilities::default(),
            permissions: admin::AdminPermissions::default(),
            session,
            bookmarks,
            progress: HashMap::new(),
        }
    }
    #[cfg(test)]
    pub(crate) fn test_account(
        session: AuthSession,
        context: UserContext,
        auth_kind: ServerAuthKind,
    ) -> Self {
        Self {
            capabilities: UserCapabilities::default(),
            permissions: admin::AdminPermissions::default(),
            session,
            context,
            auth_kind,
            bookmarks: Vec::new(),
            progress: HashMap::new(),
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaySession {
    pub id: String,
    pub audio_tracks: Vec<AudioTrack>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    #[serde(default)]
    pub index: Option<u32>,
    pub content_url: String,
    pub duration: f64,
    #[serde(default)]
    pub start_offset: f64,
    #[serde(default)]
    pub mime_type: String,
}

pub(crate) struct Stream {
    pub url: String,
    #[cfg(not(target_arch = "wasm32"))]
    pub authorization: String,
}

impl Client {
    pub(crate) async fn read_position(&self, id: &str) -> Result<(f64, bool, u64)> {
        let url = self.url(&["api", "me", "progress", id]);
        match self.json::<Progress>("GET", url, None).await {
            Ok(p) => Ok((p.current_time, p.is_finished, p.last_update)),
            Err(error) if error == status_error(404) => Ok((0.0, false, 0)),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn read_ebook_progress(
        &self,
        id: &str,
    ) -> Result<(Option<String>, f64, bool, u64)> {
        let url = self.url(&["api", "me", "progress", id]);
        match self.json::<Progress>("GET", url, None).await {
            Ok(p) => Ok((
                p.ebook_location,
                p.ebook_progress.clamp(0.0, 1.0),
                p.is_finished,
                p.last_update,
            )),
            Err(error) if error == status_error(404) => Ok((None, 0.0, false, 0)),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn listening_device(
        &self,
        id: &str,
        position: f64,
        updated: u64,
    ) -> Option<String> {
        let sessions = self.fetch_item_listening_sessions(id).await.ok()?;
        sessions
            .into_iter()
            .filter(|s| {
                s.updated_at.abs_diff(updated) <= 5_000 && (s.current_time - position).abs() < 1.0
            })
            .min_by_key(|s| s.updated_at.abs_diff(updated))?
            .device_info?
            .device_name
            .filter(|name| !name.trim().is_empty())
    }

    pub fn new(server: &str) -> Result<Self> {
        let mut base = Url::parse(server.trim()).map_err(|_| invalid_server())?;
        if !matches!(base.scheme(), "http" | "https")
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(invalid_server());
        }
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        Ok(Self { base, token: None })
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    pub fn authorized(session: &AuthSession) -> Result<Self> {
        let mut client = Self::new(&session.server)?;
        client.token = Some(session.token.clone());
        Ok(client)
    }

    /// Discovers which sign-in methods (`local`, `openid`) the Audiobookshelf server enables.
    pub async fn server_status(&self) -> Result<oidc::ServerStatus> {
        let raw: oidc::RawStatus = self.json("GET", self.url(&["status"]), None).await?;
        if let Some(app) = raw.app.as_deref()
            && app != "audiobookshelf"
        {
            return Err(Error::Message(
                "This address does not look like an Audiobookshelf server.".into(),
            ));
        }
        let auth_methods = if raw.auth_methods.is_empty() {
            vec!["local".into()]
        } else {
            raw.auth_methods
        };
        let (openid_button_text, custom_login_message) = match raw.auth_form_data {
            Some(form) => (
                form.auth_open_id_button_text,
                form.auth_login_custom_message,
            ),
            None => (None, None),
        };
        Ok(oidc::ServerStatus {
            server: self.base.as_str().trim_end_matches('/').into(),
            server_version: raw.server_version,
            is_init: raw.is_init,
            auth_methods,
            openid_button_text,
            custom_login_message,
        })
    }

    pub fn web_oidc_url(&self, callback_url: &str) -> String {
        let mut url = self.url(&["auth", "openid"]);
        url.query_pairs_mut().append_pair("callback", callback_url);
        url.into()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn start_oidc(
        &self,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
    ) -> std::result::Result<(String, String), OidcStartError> {
        let mut url = self.url(&["auth", "openid"]);
        url.query_pairs_mut()
            .append_pair("code_challenge", code_challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("client_id", "OpenAudible")
            .append_pair("state", state);
        match transport::start_oidc_redirect(url).await {
            Ok(redirect) => Ok((redirect.location, redirect.cookies)),
            Err(transport::OidcRedirectError::RejectedRedirectUri) => {
                Err(OidcStartError::RejectedRedirectUri)
            }
            Err(transport::OidcRedirectError::Error(err)) => Err(OidcStartError::Error(err)),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn finish_oidc(
        &self,
        cookies: &str,
        code: &str,
        state: &str,
        code_verifier: &str,
    ) -> Result<Account> {
        let mut url = self.url(&["auth", "openid", "callback"]);
        url.query_pairs_mut()
            .append_pair("code", code)
            .append_pair("state", state)
            .append_pair("code_verifier", code_verifier);
        let bytes = transport::request_with_cookies("GET", url, cookies, None, JSON_LIMIT).await?;
        let response: UserResponse =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        self.account(response.user, None, ServerAuthKind::Oidc)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn refresh_session(
        &self,
        refresh_token: &str,
        auth_kind: ServerAuthKind,
    ) -> Result<Account> {
        let bytes = transport::request_with_cookies(
            "POST",
            self.url(&["auth", "refresh"]),
            "",
            Some(("x-refresh-token", refresh_token)),
            JSON_LIMIT,
        )
        .await?;
        let response: UserResponse =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        self.account(response.user, None, auth_kind)
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn refresh_session(
        &self,
        _refresh_token: &str,
        auth_kind: ServerAuthKind,
    ) -> Result<Account> {
        let response: UserResponse = self
            .json("POST", self.url(&["auth", "refresh"]), None)
            .await?;
        self.account(response.user, None, auth_kind)
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<Account> {
        let url = self.url(&["login"]);
        let response: UserResponse = self
            .json(
                "POST",
                url,
                Some(json!({"username": username, "password": password})),
            )
            .await?;
        self.account(response.user, None, ServerAuthKind::Password)
    }

    /// Verifies an API key against the configured server and uses its owner as the account.
    pub async fn login_with_key(mut self, key: String) -> Result<Account> {
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Error::Message(crate::t!("onboarding.invalid_key").into()));
        }
        self.token = Some(key);
        self.authorize_with_kind(ServerAuthKind::ApiKey).await
    }

    pub async fn login_with_oidc_token(mut self, token: String) -> Result<Account> {
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Message(
                crate::t!("onboarding.oidc_missing_token").into(),
            ));
        }
        self.token = Some(token);
        self.authorize_with_kind(ServerAuthKind::Oidc).await
    }

    pub async fn authorize(&self) -> Result<Account> {
        self.authorize_with_kind(ServerAuthKind::Password).await
    }

    pub async fn authorize_with_kind(&self, auth_kind: ServerAuthKind) -> Result<Account> {
        let token = self.token.clone().ok_or_else(|| Error::Http(401))?;
        let response: UserResponse = self
            .json("POST", self.url(&["api", "authorize"]), None)
            .await?;
        self.account(response.user, Some(token), auth_kind)
    }
    pub async fn fetch_libraries(&self) -> Result<Vec<Library>> {
        #[derive(Deserialize)]
        struct Response {
            libraries: Vec<Library>,
        }
        let response: Response = self
            .json("GET", self.url(&["api", "libraries"]), None)
            .await?;
        Ok(response.libraries)
    }

    pub async fn fetch_library_items(&self, id: &str) -> Result<Vec<Book>> {
        #[derive(Deserialize)]
        struct Response {
            results: Vec<Item>,
            total: Option<usize>,
        }
        let mut books = Vec::new();
        for page in 0..50 {
            let mut url = self.url(&["api", "libraries", id, "items"]);
            url.query_pairs_mut()
                .append_pair("limit", "200")
                .append_pair("page", &page.to_string());
            let response: Response = self.json("GET", url, None).await?;
            let count = response.results.len();
            books.extend(response.results.into_iter().map(Item::into_book));
            if count < 200 || response.total.is_some_and(|total| books.len() >= total) {
                self.enrich_library_facets(id, &mut books).await;
                books.sort_by_key(|book| std::cmp::Reverse(book.added_at));
                return Ok(books);
            }
        }
        Err(Error::Message(
            "This library exceeds the 10,000-item limit.".into(),
        ))
    }

    async fn enrich_library_facets(&self, library_id: &str, books: &mut [Book]) {
        if books.is_empty() {
            return;
        }
        let known_authors = self.fetch_library_authors(library_id).await;
        let known_narrators = self.fetch_library_narrators(library_id).await;
        let series_by_book = self.fetch_library_series(library_id).await;
        for book in books.iter_mut() {
            if book.authors.is_empty() && !book.author.is_empty() && !known_authors.is_empty() {
                book.authors = match_known_contributors(&book.author, &known_authors);
            }
            if book.narrators.is_empty() && !book.narrator.is_empty() && !known_narrators.is_empty()
            {
                book.narrators = match_known_contributors(&book.narrator, &known_narrators);
            }
            if book.series_entries.is_empty()
                && let Some(entries) = series_by_book.get(&book.id)
            {
                book.series_entries = entries.clone();
                if book.series.is_empty() {
                    book.series = entries
                        .iter()
                        .map(SeriesEntry::display_label)
                        .collect::<Vec<_>>()
                        .join(", ");
                }
            }
        }
    }

    async fn fetch_library_authors(&self, library_id: &str) -> Vec<Contributor> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            authors: Vec<ApiNamed>,
        }
        let url = self.url(&["api", "libraries", library_id, "authors"]);
        self.json::<Response>("GET", url, None)
            .await
            .map(|r| {
                r.authors
                    .into_iter()
                    .filter_map(ApiNamed::into_contributor)
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn fetch_library_narrators(&self, library_id: &str) -> Vec<Contributor> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            narrators: Vec<ApiNamed>,
        }
        let url = self.url(&["api", "libraries", library_id, "narrators"]);
        self.json::<Response>("GET", url, None)
            .await
            .map(|r| {
                r.narrators
                    .into_iter()
                    .filter_map(ApiNamed::into_contributor)
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn fetch_library_series(&self, library_id: &str) -> HashMap<String, Vec<SeriesEntry>> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            results: Vec<ApiLibrarySeries>,
            total: Option<usize>,
        }
        #[derive(Deserialize)]
        struct ApiLibrarySeries {
            id: Option<String>,
            name: String,
            #[serde(default)]
            books: Vec<ApiSeriesBook>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ApiSeriesBook {
            id: String,
            #[serde(default, deserialize_with = "opt_string_or_num")]
            series_sequence: Option<String>,
            media: Option<ApiSeriesMedia>,
        }
        #[derive(Deserialize)]
        struct ApiSeriesMedia {
            metadata: Option<Metadata>,
        }
        let mut by_book: HashMap<String, Vec<SeriesEntry>> = HashMap::new();
        let mut seen = 0usize;
        for page in 0..50 {
            let mut url = self.url(&["api", "libraries", library_id, "series"]);
            url.query_pairs_mut()
                .append_pair("limit", "200")
                .append_pair("page", &page.to_string());
            let Ok(response) = self.json::<Response>("GET", url, None).await else {
                break;
            };
            let count = response.results.len();
            seen += count;
            for series in response.results {
                let series_name = series.name.trim();
                if series_name.is_empty() {
                    continue;
                }
                let series_id = clean_opt_id(series.id);
                let target_fold = fold_text(series_name);
                for book in series.books {
                    let meta = book.media.and_then(|m| m.metadata);
                    let sequence = clean_opt_seq(book.series_sequence)
                        .or_else(|| {
                            meta.as_ref().and_then(|m| {
                                m.series
                                    .iter()
                                    .find(|s| {
                                        (series_id.is_some()
                                            && clean_opt_id(s.id.clone()) == series_id)
                                            || fold_text(s.name.trim()) == target_fold
                                    })
                                    .and_then(|s| clean_opt_seq(s.sequence.clone()))
                            })
                        })
                        .or_else(|| {
                            meta.as_ref()
                                .and_then(|m| m.series_name.as_deref())
                                .and_then(|raw| extract_series_sequence(raw, series_name))
                        });
                    by_book.entry(book.id).or_default().push(SeriesEntry {
                        id: series_id.clone(),
                        name: series_name.to_owned(),
                        sequence,
                    });
                }
            }
            if count < 200 || response.total.is_some_and(|total| seen >= total) {
                break;
            }
        }
        by_book
    }

    pub async fn fetch_item_detail(&self, id: &str) -> Result<Book> {
        let mut url = self.url(&["api", "items", id]);
        url.query_pairs_mut().append_pair("expanded", "1");
        let item: Item = self.json("GET", url, None).await?;
        Ok(item.into_book())
    }

    /// The book's audio files with their direct file URLs and sizes, for downloading. Unlike
    /// [`Client::start_play_session`], this does not start a listening session.
    pub async fn fetch_item_tracks(
        &self,
        id: &str,
    ) -> Result<(Vec<Chapter>, Vec<crate::downloads::RemoteTrack>)> {
        #[derive(Deserialize)]
        struct Expanded {
            media: ExpandedMedia,
        }
        #[derive(Deserialize)]
        struct ExpandedMedia {
            #[serde(default)]
            chapters: Vec<Chapter>,
            #[serde(default)]
            tracks: Vec<ExpandedTrack>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ExpandedTrack {
            content_url: String,
            #[serde(default)]
            start_offset: f64,
            #[serde(default)]
            duration: f64,
            #[serde(default)]
            mime_type: String,
            #[serde(default)]
            metadata: Option<TrackMeta>,
        }
        #[derive(Deserialize)]
        struct TrackMeta {
            #[serde(default)]
            size: u64,
        }
        let mut url = self.url(&["api", "items", id]);
        url.query_pairs_mut().append_pair("expanded", "1");
        let item: Expanded = self.json("GET", url, None).await?;
        let mut chapters = item.media.chapters;
        normalize_chapters(&mut chapters);
        let tracks = item
            .media
            .tracks
            .into_iter()
            .map(|t| crate::downloads::RemoteTrack {
                size: t.metadata.map_or(0, |m| m.size),
                content_url: t.content_url,
                start_offset: t.start_offset,
                duration: t.duration,
                mime_type: t.mime_type,
            })
            .collect();
        Ok((chapters, tracks))
    }

    pub async fn start_play_session(&self, id: &str) -> Result<PlaySession> {
        self.start_play_session_for(id, &sessions::DeviceInfo::ephemeral())
            .await
    }

    /// Opens a playback session for a network receiver without enabling the browser's
    /// credential-injecting service worker. Track streaming uses the session-scoped public
    /// endpoint so the receiver never receives account tokens.
    pub async fn start_cast_session(&self, id: &str) -> Result<PlaySession> {
        let url = self.url(&["api", "items", id, "play"]);
        let mut play: PlaySession = self
            .json(
                "POST",
                url,
                Some(json!({
                    "deviceInfo": {
                        "deviceId": "openaudible",
                        "clientName": "OpenAudible",
                        "deviceName": "OpenAudible",
                    },
                    "mediaPlayer": "upnp-dlna",
                    "forceDirectPlay": true,
                    "supportedMimeTypes": ["audio/mpeg", "audio/mp4", "audio/aac", "audio/ogg", "audio/wav", "audio/flac"],
                })),
            )
            .await?;
        valid_session_id(&play.id)?;
        if play.audio_tracks.is_empty() {
            return Err(Error::Message(
                "This audiobook has no playable audio tracks.".into(),
            ));
        }
        play.audio_tracks
            .sort_by(|a, b| a.start_offset.total_cmp(&b.start_offset));
        for (pos, track) in play.audio_tracks.iter().enumerate() {
            let idx = track.index.unwrap_or((pos + 1) as u32);
            self.public_session_track_url(&play.id, idx)?;
        }
        Ok(play)
    }

    /// Session-scoped public stream URL for casting (`/public/session/:id/track/:index`).
    /// Contains no account token and becomes invalid as soon as the session closes.
    pub fn public_session_track_url(&self, session_id: &str, track_index: u32) -> Result<String> {
        let sid = valid_session_id(session_id)?;
        let index = track_index.to_string();
        let url = self.url(&["public", "session", sid, "track", &index]);
        debug_assert!(
            url.username().is_empty() && url.password().is_none() && url.query().is_none()
        );
        Ok(url.into())
    }

    /// Saves the listening position. With `finished` unset, the server decides: it marks the
    /// book finished within the app's finish margin of the end. `Some` sets it explicitly.
    pub async fn sync_progress(
        &self,
        id: &str,
        position: f64,
        duration: f64,
        finished: Option<bool>,
    ) -> Result<()> {
        let url = self.url(&["api", "me", "progress", id]);
        self.patch_audio_progress(url, position, duration, finished)
            .await
    }

    async fn patch_audio_progress(
        &self,
        url: Url,
        position: f64,
        duration: f64,
        finished: Option<bool>,
    ) -> Result<()> {
        // ABS resets the cursor to zero when isFinished changes to false.
        let body = match finished {
            Some(mark) if mark || position == 0.0 => json!({
                "currentTime": position,
                "duration": duration,
                "isFinished": mark,
            }),
            _ => json!({
                "currentTime": position,
                "duration": duration,
                "progress": if duration > 0.0 { (position / duration).clamp(0.0, 1.0) } else { 0.0 },
                "markAsFinishedTimeRemaining": if finished.is_some() { 0.0 } else { crate::model::finish_margin(duration) },
            }),
        };
        self.bytes("PATCH", url, Some(body), JSON_LIMIT).await?;
        Ok(())
    }

    /// Saves the ebook reading position without touching companion audiobook playback position.
    /// Only sets `isFinished` when `finished` is `Some` (e.g., for ebook-only items).
    pub async fn sync_ebook_progress(
        &self,
        id: &str,
        location: Option<&str>,
        progress: f64,
        finished: Option<bool>,
    ) -> Result<()> {
        let url = self.url(&["api", "me", "progress", id]);
        let mut obj = serde_json::Map::new();
        obj.insert(
            "ebookLocation".into(),
            location.map_or(Value::Null, |loc| Value::String(loc.to_owned())),
        );
        obj.insert("ebookProgress".into(), json!(progress.clamp(0.0, 1.0)));
        if let Some(finished) = finished {
            obj.insert("isFinished".into(), Value::Bool(finished));
        }
        self.bytes("PATCH", url, Some(Value::Object(obj)), JSON_LIMIT)
            .await?;
        Ok(())
    }

    /// Fetches the raw bytes of the item's ebook file (`GET /api/items/:id/ebook` or `/:ino`).
    pub async fn fetch_ebook_bytes(&self, id: &str, ino: Option<&str>) -> Result<Vec<u8>> {
        let url = match ino.filter(|s| !s.is_empty()) {
            Some(ino) => self.url(&["api", "items", id, "ebook", ino]),
            None => self.url(&["api", "items", id, "ebook"]),
        };
        transport::request_raw(
            "GET",
            url,
            self.token.as_deref(),
            None,
            None,
            Vec::new(),
            crate::reader::MAX_EBOOK_BYTES,
            120,
            None,
        )
        .await?
        .checked()
    }

    pub async fn fetch_cover_bytes(&self, id: &str) -> Result<Vec<u8>> {
        let mut url = self.url(&["api", "items", id, "cover"]);
        url.query_pairs_mut().append_pair("width", "400");
        self.bytes("GET", url, None, COVER_LIMIT).await
    }

    /// Authenticated item URL on the server (requires sign-in, contains no account token).
    pub fn private_item_url(&self, id: &str) -> String {
        self.url(&["item", id]).into()
    }

    pub(crate) fn media_url(&self, path: &str) -> Result<Url> {
        let path = path.strip_prefix('/').unwrap_or(path);
        if !path.starts_with("api/") {
            return Err(Error::Message(
                "Audiobookshelf returned an invalid stream URL.".into(),
            ));
        }
        let url = self
            .base
            .join(path)
            .map_err(|_| Error::Message(crate::t!("error.stream_url").into()))?;
        if url.origin() != self.base.origin()
            || !url
                .path()
                .strip_prefix(self.base.path())
                .is_some_and(|p| p.starts_with("api/"))
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Message(
                "Audiobookshelf returned an invalid stream URL.".into(),
            ));
        }
        Ok(url)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn media_token(&self) -> &str {
        self.token.as_deref().expect("authenticated download")
    }

    pub(crate) fn stream(&self, path: &str) -> Result<Stream> {
        #[cfg(target_arch = "wasm32")]
        if self.token.is_none() && path.starts_with("blob:") {
            return Ok(Stream {
                url: path.to_owned(),
            });
        }
        let url = self.media_url(path)?;
        #[cfg(target_arch = "wasm32")]
        {
            let token = self.token.as_deref().ok_or_else(|| Error::Http(401))?;
            Ok(Stream {
                url: transport::authorize_media(&self.base, token, &url)?,
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        Ok(Stream {
            url: url.into(),
            authorization: format!(
                "Bearer {}",
                self.token.as_deref().ok_or_else(|| Error::Http(401))?
            ),
        })
    }

    /// Stops browser audio requests from using this account. Call when it signs out or its
    /// source is removed; native builds send the account per request and keep nothing.
    pub fn revoke_media(&self) {
        #[cfg(target_arch = "wasm32")]
        if let Some(token) = &self.token {
            transport::revoke_media(&self.base, token);
        }
    }

    /// Stops browser audio requests from using any account.
    pub fn revoke_all_media() {
        #[cfg(target_arch = "wasm32")]
        transport::revoke_all_media();
    }

    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("HTTP URL")
            .pop_if_empty()
            .extend(segments);
        url
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: &str,
        url: Url,
        body: Option<Value>,
    ) -> Result<T> {
        let bytes = self.bytes(method, url, body, JSON_LIMIT).await?;
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)
    }

    async fn bytes(
        &self,
        method: &str,
        url: Url,
        body: Option<Value>,
        limit: usize,
    ) -> Result<Vec<u8>> {
        transport::request(
            method,
            url,
            self.token.as_deref(),
            body.map(|value| value.to_string()),
            limit,
        )
        .await
    }
    pub(in crate::api) async fn raw_request(
        &self,
        method: &str,
        url: Url,
        body: Option<Value>,
        limit: usize,
    ) -> Result<RawResponse> {
        json_request(
            method,
            url,
            self.token.as_deref(),
            None,
            body.map(|value| value.to_string()),
            limit,
        )
        .await
    }

    pub(in crate::api) async fn public_request(
        method: &str,
        url: Url,
        cookie: Option<&str>,
        body: Option<Value>,
        limit: usize,
    ) -> Result<RawResponse> {
        json_request(
            method,
            url,
            None,
            cookie,
            body.map(|value| value.to_string()),
            limit,
        )
        .await
    }

    fn account(
        &self,
        user: User,
        fallback: Option<String>,
        auth_kind: ServerAuthKind,
    ) -> Result<Account> {
        if !user.is_active || user.is_locked {
            return Err(Error::Http(403));
        }
        let token = fallback
            .or_else(|| match auth_kind {
                ServerAuthKind::ApiKey => None,
                ServerAuthKind::Oidc => user.access_token.filter(|t| !t.is_empty()).or(user.token),
                ServerAuthKind::Password => {
                    user.token.filter(|t| !t.is_empty()).or(user.access_token)
                }
            })
            .filter(|t| !t.is_empty())
            .ok_or(Error::InvalidResponse)?;
        let is_admin = matches!(user.user_type.as_str(), "root" | "admin");
        Ok(Account {
            context: UserContext {
                download: is_admin || user.permissions.download,
                guest: user.user_type == "guest",
            },
            auth_kind,
            session: AuthSession {
                server: self.base.as_str().trim_end_matches('/').into(),
                username: user.username,
                token,
                refresh_token: if auth_kind == ServerAuthKind::ApiKey {
                    None
                } else {
                    user.refresh_token.filter(|t| !t.is_empty())
                },
                is_admin,
            },
            bookmarks: user.bookmarks,
            capabilities: UserCapabilities::from_raw(&user.user_type, Some(&user.permissions)),
            permissions: admin::AdminPermissions {
                user_type: user.user_type,
                ..user.permissions
            },
            progress: user
                .media_progress
                .into_iter()
                .map(|p| ((p.library_item_id.clone(), p.episode_id.clone()), p))
                .collect(),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
pub enum OidcStartError {
    RejectedRedirectUri,
    Error(Error),
}
fn default_true() -> bool {
    true
}

fn invalid_server() -> Error {
    Error::InvalidAddress
}

fn valid_session_id(id: &str) -> Result<&str> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Error::Message(
            "Audiobookshelf returned an invalid session id.".into(),
        ));
    }
    Ok(id)
}

pub(crate) fn no_libraries() -> Error {
    Error::Message(crate::t!("onboarding.no_supported_libraries").into())
}

pub(crate) fn status_error(status: u16) -> Error {
    Error::Http(status)
}

#[derive(Deserialize)]
struct UserResponse {
    user: User,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    #[serde(default, rename = "type")]
    user_type: String,
    #[serde(default)]
    permissions: admin::AdminPermissions,
    username: String,
    access_token: Option<String>,
    refresh_token: Option<String>,
    #[serde(default = "default_true")]
    is_active: bool,
    #[serde(default)]
    is_locked: bool,
    token: Option<String>,
    #[serde(default)]
    media_progress: Vec<Progress>,
    #[serde(default)]
    bookmarks: Vec<ServerBookmark>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    #[serde(default)]
    library_item_id: String,
    #[serde(default)]
    episode_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_f64")]
    current_time: f64,
    #[serde(default)]
    is_finished: bool,
    #[serde(default)]
    last_update: u64,
    #[serde(default)]
    ebook_location: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_f64")]
    ebook_progress: f64,
}

fn deserialize_null_f64<'de, D>(deserializer: D) -> std::result::Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(0.0))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    #[serde(default)]
    library_id: Option<String>,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    is_missing: bool,
    #[serde(default)]
    is_invalid: bool,
    media: Media,
    user_media_progress: Option<Progress>,
    #[serde(default)]
    added_at: u64,
}

fn normalize_chapters(chapters: &mut Vec<Chapter>) {
    chapters.retain(|chapter| chapter.start >= 0.0 && chapter.start < chapter.end);
    chapters.sort_by(|a, b| a.start.total_cmp(&b.start));
}

impl Item {
    fn into_book(self) -> Book {
        let Media {
            metadata,
            duration,
            cover_path,
            num_chapters,
            num_audio_files,
            num_tracks,
            ebook_format: media_ebook_format,
            ebook_file,
            mut chapters,
        } = self.media;
        let duration = duration.unwrap_or(0.0).max(0.0);
        normalize_chapters(&mut chapters);
        let position = self
            .user_media_progress
            .as_ref()
            .map_or(0.0, |p| p.current_time.clamp(0.0, duration));
        let last_listened_at = self
            .user_media_progress
            .as_ref()
            .map_or(0, |p| p.last_update);
        let ebook_location = self
            .user_media_progress
            .as_ref()
            .and_then(|p| p.ebook_location.clone())
            .filter(|loc| !loc.is_empty());
        let ebook_progress = self
            .user_media_progress
            .as_ref()
            .map_or(0.0, |p| p.ebook_progress.clamp(0.0, 1.0));
        let last_read_at = if ebook_progress > 0.0 || ebook_location.is_some() {
            last_listened_at
        } else {
            0
        };
        let ebook_only = num_tracks.or(num_audio_files) == Some(0)
            || (ebook_file.is_some()
                && num_tracks.or(num_audio_files).unwrap_or(0) == 0
                && duration == 0.0);
        let is_finished = self.user_media_progress.is_some_and(|p| p.is_finished);
        let finished = if ebook_only {
            is_finished
        } else {
            is_finished || crate::model::reached_end(position, duration)
        };
        let parsed_ebook_file = ebook_file.map(|ef| {
            let meta = ef.metadata.unwrap_or_default();
            let filename = meta.filename.unwrap_or_default();
            let fmt = ef
                .ebook_format
                .or(ef.format)
                .or_else(|| meta.ext.map(|e| e.trim_start_matches('.').to_owned()))
                .or_else(|| filename.rsplit_once('.').map(|(_, ext)| ext.to_owned()))
                .unwrap_or_default();
            crate::model::EbookFile {
                ino: ef.ino,
                format: crate::reader::normalize_format_str(&fmt).unwrap_or_default(),
                filename,
                size: meta.size,
            }
        });
        let ebook_format = media_ebook_format
            .as_deref()
            .and_then(crate::reader::normalize_format_str)
            .or_else(|| {
                parsed_ebook_file
                    .as_ref()
                    .and_then(|ef| crate::reader::normalize_format_str(&ef.format))
            });
        let authors: Vec<Contributor> = metadata
            .authors
            .into_iter()
            .filter_map(ApiNamed::into_contributor)
            .collect();
        let narrators: Vec<Contributor> = metadata
            .narrators
            .into_iter()
            .filter_map(ApiNarrator::into_contributor)
            .collect();
        let series_entries: Vec<SeriesEntry> = metadata
            .series
            .into_iter()
            .filter_map(ApiSeries::into_entry)
            .collect();
        Book {
            id: self.id.clone(),
            source_id: String::new(),
            source_name: String::new(),
            source_kind: SourceKind::Server,
            remote_id: Some(self.id),
            episode_id: None,
            title: metadata.title.unwrap_or_else(|| "Untitled".into()),
            author: join_or_fallback(
                metadata.author_name,
                authors.iter().map(|c| c.name.as_str()),
            ),
            narrator: join_or_fallback(
                metadata.narrator_name,
                narrators.iter().map(|c| c.name.as_str()),
            ),
            authors,
            narrators,
            description: plain_description(metadata.description.unwrap_or_default()),
            series: match metadata.series_name {
                Some(text) if !text.trim().is_empty() => text,
                _ => series_entries
                    .iter()
                    .map(SeriesEntry::display_label)
                    .collect::<Vec<_>>()
                    .join(", "),
            },
            series_entries,
            genres: metadata.genres,
            year: metadata.published_year.unwrap_or_default(),
            language: metadata.language.unwrap_or_default(),
            ebook_only,
            duration,
            has_cover: cover_path.is_some_and(|path| !path.is_empty()),
            chapter_count: num_chapters.unwrap_or(chapters.len()),
            chapters,
            position,
            finished,
            added_at: self.added_at,
            last_listened_at,
            ebook_format,
            ebook_file: parsed_ebook_file,
            ebook_location,
            ebook_progress,
            last_read_at,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Media {
    metadata: Metadata,
    num_audio_files: Option<usize>,
    num_tracks: Option<usize>,
    ebook_format: Option<String>,
    ebook_file: Option<ApiEbookFile>,
    duration: Option<f64>,
    cover_path: Option<String>,
    num_chapters: Option<usize>,
    #[serde(default)]
    chapters: Vec<Chapter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiEbookFile {
    ino: Option<String>,
    ebook_format: Option<String>,
    format: Option<String>,
    metadata: Option<ApiEbookMeta>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiEbookMeta {
    filename: Option<String>,
    ext: Option<String>,
    #[serde(default)]
    size: u64,
}
#[cfg(test)]
#[test]
fn ebook_only_and_companion_text_are_distinct_even_without_duration() {
    for (tracks, ebook_only) in [(0, true), (1, false)] {
        let item: Item = serde_json::from_value(json!({"id":"text", "media": {
            "metadata": {}, "ebookFile": {"format": "epub"}, "numTracks": tracks
        }}))
        .unwrap();
        assert_eq!(item.into_book().ebook_only, ebook_only);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    title: Option<String>,
    author_name: Option<String>,
    #[serde(default)]
    authors: Vec<ApiNamed>,
    narrator_name: Option<String>,
    #[serde(default)]
    narrators: Vec<ApiNarrator>,
    description: Option<String>,
    series_name: Option<String>,
    #[serde(default)]
    series: Vec<ApiSeries>,
    #[serde(default)]
    genres: Vec<String>,
    published_year: Option<String>,
    language: Option<String>,
}

#[derive(Deserialize)]
struct ApiNamed {
    id: Option<String>,
    name: String,
}

impl ApiNamed {
    fn into_contributor(self) -> Option<Contributor> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| Contributor {
            id: clean_opt_id(self.id),
            name: name.to_owned(),
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ApiNarrator {
    Name(String),
    Named(ApiNamed),
}

impl ApiNarrator {
    fn into_contributor(self) -> Option<Contributor> {
        match self {
            Self::Name(name) => {
                let name = name.trim();
                (!name.is_empty()).then(|| Contributor {
                    id: None,
                    name: name.to_owned(),
                })
            }
            Self::Named(named) => named.into_contributor(),
        }
    }
}

#[derive(Deserialize)]
struct ApiSeries {
    id: Option<String>,
    name: String,
    #[serde(default, deserialize_with = "opt_string_or_num")]
    sequence: Option<String>,
}

impl ApiSeries {
    fn into_entry(self) -> Option<SeriesEntry> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| SeriesEntry {
            id: clean_opt_id(self.id),
            name: name.to_owned(),
            sequence: clean_opt_seq(self.sequence),
        })
    }
}

fn clean_opt_id(id: Option<String>) -> Option<String> {
    id.and_then(|s| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_owned())
    })
}

fn clean_opt_seq(seq: Option<String>) -> Option<String> {
    seq.and_then(|s| {
        let t = s.trim().trim_start_matches('#').trim();
        (!t.is_empty()).then(|| t.to_owned())
    })
}

fn join_or_fallback<'a>(primary: Option<String>, items: impl Iterator<Item = &'a str>) -> String {
    if let Some(text) = primary.filter(|s| !s.trim().is_empty()) {
        return text;
    }
    items.collect::<Vec<_>>().join(", ")
}

fn opt_string_or_num<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// Matches a display credit string (such as `"Smith, John, Author B"`) against known library
/// contributors sorted longest-first so names containing commas stay intact.
fn match_known_contributors(raw: &str, known: &[Contributor]) -> Vec<Contributor> {
    let mut sorted: Vec<&Contributor> =
        known.iter().filter(|c| !c.name.trim().is_empty()).collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.name.trim().len()));
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        rest = rest
            .trim_start_matches([',', ';', '&', '/', ' '])
            .trim_start();
        if rest.is_empty() {
            break;
        }
        let matched = sorted.iter().find_map(|c| {
            let name = c.name.trim();
            let after = rest.strip_prefix(name)?;
            if after.is_empty() || after.starts_with([',', ';', '&', '/']) {
                Some((*c, after))
            } else {
                None
            }
        });
        if let Some((contributor, after)) = matched {
            out.push(contributor.clone());
            rest = after;
        } else if let Some(pos) = rest.find([',', ';', '&', '/']) {
            let part = rest[..pos].trim();
            if !part.is_empty() {
                out.push(Contributor {
                    id: None,
                    name: part.to_owned(),
                });
            }
            rest = &rest[pos + 1..];
        } else {
            out.extend(people(rest).map(|name| Contributor {
                id: None,
                name: name.to_owned(),
            }));
            break;
        }
    }
    out
}

/// Extracts the sequence for `series_name` from an ABS `seriesName` string such as
/// `"Second Series #10, First, Series #1.5"`.
fn extract_series_sequence(series_name_str: &str, series_name: &str) -> Option<String> {
    let target = series_name.trim();
    if target.is_empty() {
        return None;
    }
    let mut search_from = 0usize;
    while let Some(rel) = series_name_str[search_from..].find(target) {
        let start = search_from + rel;
        let at_boundary = start == 0 || series_name_str[..start].ends_with(", ");
        let after_idx = start + target.len();
        if at_boundary {
            let after = &series_name_str[after_idx..];
            if let Some(seq_part) = after.strip_prefix(" #") {
                let seq = seq_part.split(", ").next().unwrap_or(seq_part).trim();
                return (!seq.is_empty()).then(|| seq.to_owned());
            }
            if after.is_empty() || after.starts_with(", ") {
                return None;
            }
        }
        search_from = after_idx;
    }
    None
}

fn plain_description(value: String) -> String {
    let mut out = String::new();
    let mut pending = value.as_str();
    while let Some((text, tag)) = pending.split_once('<') {
        let Some((tag, rest)) = tag.split_once('>') else {
            break;
        };
        out.push_str(text);
        if matches!(tag.trim(), "/p" | "/div" | "br" | "br/" | "br /") {
            out.push('\n');
        }
        pending = rest;
    }
    out.push_str(pending);
    out.trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
