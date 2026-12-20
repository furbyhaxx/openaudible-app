use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::Url;

use crate::model::{AuthSession, Book, Bookmark, Chapter, Library};
use crate::sources::SourceKind;

#[cfg(not(target_arch = "wasm32"))]
#[path = "api_native.rs"]
mod transport;
#[cfg(target_arch = "wasm32")]
#[path = "api_web.rs"]
mod transport;

#[cfg(target_arch = "wasm32")]
pub(crate) async fn ensure_browser_media() -> Result<()> {
    transport::enable_media().await
}
mod search;

const JSON_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const COVER_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self(message)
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
    pub bookmarks: Vec<Bookmark>,
    progress: HashMap<String, Progress>,
}

impl Account {
    pub fn apply_progress(&self, book: &mut Book) {
        let lookup = book.remote_id.as_deref().unwrap_or(&book.id);
        if let Some(progress) = self.progress.get(lookup) {
            book.position = progress.current_time.clamp(0.0, book.duration);
            book.finished =
                progress.is_finished || crate::model::reached_end(book.position, book.duration);
            book.last_listened_at = progress.last_update;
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

    pub(crate) async fn listening_device(
        &self,
        id: &str,
        position: f64,
        updated: u64,
    ) -> Option<String> {
        #[derive(Deserialize)]
        struct Sessions {
            sessions: Vec<Session>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Session {
            updated_at: u64,
            current_time: f64,
            device_info: Option<Device>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Device {
            device_name: Option<String>,
        }
        let url = self.url(&["api", "me", "item", "listening-sessions", id]);
        let result: Sessions = self.json("GET", url, None).await.ok()?;
        result
            .sessions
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

    pub fn authorized(session: &AuthSession) -> Result<Self> {
        let mut client = Self::new(&session.server)?;
        client.token = Some(session.token.clone());
        Ok(client)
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
        let token = response
            .user
            .token
            .clone()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| Error("Audiobookshelf did not return a login token.".into()))?;
        Ok(self.account(response.user, token))
    }

    /// Verifies an API key against the configured server and uses its owner as the account.
    pub async fn login_with_key(mut self, key: String) -> Result<Account> {
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Error(crate::t!("onboarding.invalid_key").into()));
        }
        self.token = Some(key);
        self.authorize().await
    }

    pub async fn authorize(&self) -> Result<Account> {
        let token = self
            .token
            .clone()
            .ok_or_else(|| Error("Sign in first.".into()))?;
        let response: UserResponse = self
            .json("POST", self.url(&["api", "authorize"]), None)
            .await?;
        Ok(self.account(response.user, token))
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
                books.sort_by_key(|book| std::cmp::Reverse(book.added_at));
                return Ok(books);
            }
        }
        Err(Error("This library exceeds the 10,000-item limit.".into()))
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
        #[cfg(target_arch = "wasm32")]
        transport::enable_media().await?;
        let url = self.url(&["api", "items", id, "play"]);
        let mut play: PlaySession = self.json("POST", url, Some(json!({
            "deviceInfo": {"deviceId": "openaudible", "clientName": "OpenAudible"},
            "forceDirectPlay": true,
            "supportedMimeTypes": ["audio/mpeg", "audio/mp4", "audio/aac", "audio/ogg", "audio/wav", "audio/flac"],
        }))).await?;
        if play.audio_tracks.is_empty() {
            return Err(Error("This audiobook has no playable audio tracks.".into()));
        }
        for track in &play.audio_tracks {
            self.stream(&track.content_url)?;
        }
        play.audio_tracks
            .sort_by(|a, b| a.start_offset.total_cmp(&b.start_offset));
        Ok(play)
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
        let body = match finished {
            Some(finished) => json!({
                "currentTime": position,
                "duration": duration,
                "isFinished": finished,
            }),
            None => json!({
                "currentTime": position,
                "duration": duration,
                "progress": if duration > 0.0 { (position / duration).clamp(0.0, 1.0) } else { 0.0 },
                "markAsFinishedTimeRemaining": crate::model::finish_margin(duration),
            }),
        };
        self.bytes("PATCH", url, Some(body), JSON_LIMIT).await?;
        Ok(())
    }

    pub async fn fetch_cover_bytes(&self, id: &str) -> Result<Vec<u8>> {
        let mut url = self.url(&["api", "items", id, "cover"]);
        url.query_pairs_mut().append_pair("width", "400");
        self.bytes("GET", url, None, COVER_LIMIT).await
    }

    pub fn share_url(&self, id: &str) -> String {
        self.url(&["item", id]).into()
    }

    pub(crate) fn media_url(&self, path: &str) -> Result<Url> {
        let path = path.strip_prefix('/').unwrap_or(path);
        if !path.starts_with("api/") {
            return Err(Error(
                "Audiobookshelf returned an invalid stream URL.".into(),
            ));
        }
        let url = self
            .base
            .join(path)
            .map_err(|_| Error("Audiobookshelf returned an invalid stream URL.".into()))?;
        if url.origin() != self.base.origin()
            || !url
                .path()
                .strip_prefix(self.base.path())
                .is_some_and(|p| p.starts_with("api/"))
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error(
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
            let token = self
                .token
                .as_deref()
                .ok_or_else(|| Error("Sign in first.".into()))?;
            Ok(Stream {
                url: transport::authorize_media(&self.base, token, &url)?,
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        Ok(Stream {
            url: url.into(),
            authorization: format!(
                "Bearer {}",
                self.token
                    .as_deref()
                    .ok_or_else(|| Error("Sign in first.".into()))?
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
        serde_json::from_slice(&bytes)
            .map_err(|error| Error(format!("Unexpected Audiobookshelf response: {error}")))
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

    fn account(&self, user: User, token: String) -> Account {
        Account {
            session: AuthSession {
                server: self.base.as_str().trim_end_matches('/').into(),
                username: user.username,
                token,
            },
            bookmarks: user.bookmarks,
            progress: user
                .media_progress
                .into_iter()
                .map(|p| (p.library_item_id.clone(), p))
                .collect(),
        }
    }
}

fn invalid_server() -> Error {
    Error("Enter a full HTTP or HTTPS server address without a username, password or query.".into())
}

pub(crate) fn no_libraries() -> Error {
    Error(crate::t!("onboarding.no_audio").into())
}

pub(crate) fn status_error(status: u16) -> Error {
    match status {
        401 | 403 => {
            Error("Audiobookshelf rejected these credentials or the session has expired.".into())
        }
        404 => Error("This resource was not found on the Audiobookshelf server.".into()),
        _ => Error(format!("Audiobookshelf returned HTTP {status}.")),
    }
}

#[derive(Deserialize)]
struct UserResponse {
    user: User,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    username: String,
    token: Option<String>,
    #[serde(default)]
    media_progress: Vec<Progress>,
    #[serde(default)]
    bookmarks: Vec<Bookmark>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    #[serde(default)]
    library_item_id: String,
    #[serde(default)]
    current_time: f64,
    #[serde(default)]
    is_finished: bool,
    #[serde(default)]
    last_update: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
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
        let finished = self.user_media_progress.is_some_and(|p| p.is_finished)
            || crate::model::reached_end(position, duration);
        Book {
            id: self.id.clone(),
            source_id: String::new(),
            source_name: String::new(),
            source_kind: SourceKind::Server,
            remote_id: Some(self.id),
            title: metadata.title.unwrap_or_else(|| "Untitled".into()),
            author: metadata.author_name.unwrap_or_default(),
            narrator: metadata.narrator_name.unwrap_or_default(),
            description: plain_description(metadata.description.unwrap_or_default()),
            series: metadata.series_name.unwrap_or_default(),
            genres: metadata.genres,
            year: metadata.published_year.unwrap_or_default(),
            language: metadata.language.unwrap_or_default(),
            ebook_only: num_tracks.or(num_audio_files) == Some(0)
                || (ebook_file.is_some()
                    && num_tracks.or(num_audio_files).unwrap_or(0) == 0
                    && duration == 0.0),
            duration,
            has_cover: cover_path.is_some_and(|path| !path.is_empty()),
            chapter_count: num_chapters.unwrap_or(chapters.len()),
            chapters,
            position,
            finished,
            added_at: self.added_at,
            last_listened_at,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Media {
    metadata: Metadata,
    num_audio_files: Option<usize>,
    num_tracks: Option<usize>,
    ebook_file: Option<serde::de::IgnoredAny>,
    duration: Option<f64>,
    cover_path: Option<String>,
    num_chapters: Option<usize>,
    #[serde(default)]
    chapters: Vec<Chapter>,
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
    narrator_name: Option<String>,
    description: Option<String>,
    series_name: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    published_year: Option<String>,
    language: Option<String>,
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
