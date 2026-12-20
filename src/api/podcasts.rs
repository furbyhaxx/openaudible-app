use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Client, Error, JSON_LIMIT, PlaySession, Result, normalize_chapters, plain_description,
    status_error,
};
use crate::downloads::RemoteTrack;
use crate::model::{Book, Chapter};
use crate::sources::SourceKind;

/// Permissions and role capabilities reported by Audiobookshelf on login or authorize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserCapabilities {
    pub is_admin: bool,
    pub can_download: bool,
    pub can_update: bool,
    pub can_delete: bool,
    pub can_upload: bool,
}

impl Default for UserCapabilities {
    fn default() -> Self {
        Self {
            is_admin: false,
            can_download: true,
            can_update: false,
            can_delete: false,
            can_upload: false,
        }
    }
}

impl UserCapabilities {
    pub(super) fn from_raw(
        user_type: &str,
        perms: Option<&super::admin::AdminPermissions>,
    ) -> Self {
        let is_admin = matches!(user_type, "root" | "admin");
        match perms {
            Some(p) => Self {
                is_admin,
                can_download: p.download,
                can_update: p.update,
                can_delete: p.delete,
                can_upload: p.upload,
            },
            None => Self {
                is_admin,
                ..Self::default()
            },
        }
    }
}

/// A podcast show inside an Audiobookshelf podcast library.
#[derive(Clone, Debug)]
pub struct PodcastShow {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub genres: Vec<String>,
    pub language: String,
    pub feed_url: Option<String>,
    pub image_url: Option<String>,
    pub has_cover: bool,
    pub num_episodes: usize,
    pub added_at: u64,
    pub episodes: Vec<PodcastEpisode>,
}

impl PodcastShow {
    /// Lightweight `Book` placeholder for rendering cover art and accent colors of a show.
    pub fn placeholder_book(&self, source_id: &str, source_name: &str) -> Book {
        Book {
            ebook_file: Default::default(),
            ebook_format: Default::default(),
            ebook_location: Default::default(),
            ebook_progress: 0.0,
            last_read_at: 0,
            authors: Default::default(),
            narrators: Default::default(),
            series_entries: Default::default(),
            id: format!("{source_id}:{}", self.id),
            source_id: source_id.to_owned(),
            source_name: source_name.to_owned(),
            source_kind: SourceKind::Server,
            remote_id: Some(self.id.clone()),
            episode_id: None,
            title: self.title.clone(),
            author: self.author.clone(),
            narrator: String::new(),
            description: self.description.clone(),
            series: String::new(),
            genres: self.genres.clone(),
            year: String::new(),
            language: self.language.clone(),
            ebook_only: false,
            duration: 0.0,
            has_cover: self.has_cover,
            chapter_count: 0,
            chapters: Vec::new(),
            position: 0.0,
            finished: false,
            added_at: self.added_at,
            last_listened_at: 0,
        }
    }
}

/// One episode belonging to a [`PodcastShow`].
#[derive(Clone, Debug)]
pub struct PodcastEpisode {
    pub id: String,
    pub library_item_id: String,
    pub season: String,
    pub episode: String,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub pub_date: String,
    pub published_at: u64,
    pub added_at: u64,
    pub duration: f64,
    pub size: u64,
    pub chapters: Vec<Chapter>,
    pub track: Option<RemoteTrack>,
}

impl PodcastEpisode {
    pub fn has_audio(&self) -> bool {
        self.track.is_some()
    }

    pub fn into_book(&self, show: &PodcastShow) -> Book {
        let mut chapters = self.chapters.clone();
        normalize_chapters(&mut chapters);
        let duration = self.duration.max(0.0);
        let year = extract_year(&self.pub_date);
        Book {
            ebook_file: Default::default(),
            ebook_format: Default::default(),
            ebook_location: Default::default(),
            ebook_progress: 0.0,
            last_read_at: 0,
            authors: Default::default(),
            narrators: Default::default(),
            series_entries: Default::default(),
            id: self.id.clone(),
            source_id: String::new(),
            source_name: String::new(),
            source_kind: SourceKind::Server,
            remote_id: Some(self.library_item_id.clone()),
            episode_id: Some(self.id.clone()),
            title: if self.title.trim().is_empty() {
                "Untitled episode".into()
            } else {
                self.title.clone()
            },
            author: if show.author.trim().is_empty() {
                show.title.clone()
            } else {
                show.author.clone()
            },
            narrator: show.title.clone(),
            description: if self.description.trim().is_empty() {
                self.subtitle.clone()
            } else {
                plain_description(self.description.clone())
            },
            series: String::new(),
            genres: show.genres.clone(),
            year,
            language: show.language.clone(),
            ebook_only: false,
            duration,
            has_cover: show.has_cover,
            chapter_count: chapters.len(),
            chapters,
            position: 0.0,
            finished: false,
            added_at: self.published_at.max(self.added_at),
            last_listened_at: 0,
        }
    }
}

/// Preview of a podcast RSS feed fetched through Audiobookshelf (`POST /api/podcasts/feed`).
#[derive(Clone, Debug)]
pub struct RssFeedPreview {
    pub title: String,
    pub author: String,
    pub description: String,
    pub feed_url: String,
    pub image_url: Option<String>,
    pub genres: Vec<String>,
    pub language: String,
    pub podcast_type: Option<String>,
    pub episodes: Vec<RssEpisodePreview>,
}

/// One episode parsed from an RSS feed preview; `raw` is forwarded to ABS when queuing server downloads.
#[derive(Clone, Debug)]
pub struct RssEpisodePreview {
    pub title: String,
    pub subtitle: String,
    pub pub_date: String,
    pub duration: Option<f64>,
    pub raw: Value,
}

/// One search hit from `GET /api/search/podcast?term=...`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PodcastSearchResult {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub feed_url: String,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub track_count: usize,
}

/// An active or queued episode download running on the ABS server.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerEpisodeDownload {
    pub id: String,
    #[serde(default)]
    pub episode_title: String,
    #[serde(default)]
    pub is_downloading: bool,
    #[serde(default)]
    pub is_finished: bool,
    #[serde(default)]
    pub failed: bool,
}

impl Client {
    /// Lists every podcast show in a podcast library and fetches each show's episodes.
    pub async fn fetch_podcast_catalog(
        &self,
        library_id: &str,
    ) -> Result<(Vec<PodcastShow>, Vec<Book>)> {
        let summaries = self.fetch_podcast_shows(library_id).await?;
        let mut shows = Vec::with_capacity(summaries.len());
        let mut books = Vec::new();
        for summary in summaries {
            let show = match self.fetch_podcast_detail(&summary.id).await {
                Ok(detailed) => detailed,
                Err(_) => summary,
            };
            for episode in &show.episodes {
                if episode.has_audio() {
                    books.push(episode.into_book(&show));
                }
            }
            shows.push(show);
        }
        Ok((shows, books))
    }

    pub async fn fetch_podcast_shows(&self, library_id: &str) -> Result<Vec<PodcastShow>> {
        #[derive(Deserialize)]
        struct Response {
            results: Vec<PodcastItemRaw>,
            total: Option<usize>,
        }
        let mut shows = Vec::new();
        for page in 0..50 {
            let mut url = self.url(&["api", "libraries", library_id, "items"]);
            url.query_pairs_mut()
                .append_pair("limit", "200")
                .append_pair("page", &page.to_string());
            let response: Response = self.json("GET", url, None).await?;
            let count = response.results.len();
            shows.extend(response.results.into_iter().map(PodcastItemRaw::into_show));
            if count < 200 || response.total.is_some_and(|total| shows.len() >= total) {
                shows.sort_by_key(|show| std::cmp::Reverse(show.added_at));
                return Ok(shows);
            }
        }
        Err(Error::Message(
            "This library exceeds the 10,000-item limit.".into(),
        ))
    }

    pub async fn fetch_podcast_detail(&self, item_id: &str) -> Result<PodcastShow> {
        let mut url = self.url(&["api", "items", item_id]);
        url.query_pairs_mut().append_pair("expanded", "1");
        let item: PodcastItemRaw = self.json("GET", url, None).await?;
        Ok(item.into_show())
    }

    pub async fn fetch_episode_detail(&self, item_id: &str, episode_id: &str) -> Result<Book> {
        let show = self.fetch_podcast_detail(item_id).await?;
        let episode = show
            .episodes
            .iter()
            .find(|ep| ep.id == episode_id)
            .ok_or_else(|| status_error(404))?;
        Ok(episode.into_book(&show))
    }

    pub async fn fetch_episode_tracks(
        &self,
        item_id: &str,
        episode_id: &str,
    ) -> Result<(Vec<Chapter>, Vec<RemoteTrack>)> {
        let show = self.fetch_podcast_detail(item_id).await?;
        let episode = show
            .episodes
            .into_iter()
            .find(|ep| ep.id == episode_id)
            .ok_or_else(|| status_error(404))?;
        let mut chapters = episode.chapters;
        normalize_chapters(&mut chapters);
        let tracks = episode.track.into_iter().collect();
        Ok((chapters, tracks))
    }

    pub async fn start_episode_play_session(
        &self,
        item_id: &str,
        episode_id: &str,
    ) -> Result<PlaySession> {
        self.play_media_session(
            item_id,
            Some(episode_id),
            &super::sessions::DeviceInfo::ephemeral(),
        )
        .await
    }

    pub(crate) async fn read_episode_position(
        &self,
        item_id: &str,
        episode_id: &str,
    ) -> Result<(f64, bool, u64)> {
        let url = self.url(&["api", "me", "progress", item_id, episode_id]);
        match self.json::<super::Progress>("GET", url, None).await {
            Ok(p) => Ok((p.current_time, p.is_finished, p.last_update)),
            Err(error) if error == status_error(404) => Ok((0.0, false, 0)),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn sync_episode_progress(
        &self,
        item_id: &str,
        episode_id: &str,
        position: f64,
        duration: f64,
        finished: Option<bool>,
    ) -> Result<()> {
        let url = self.url(&["api", "me", "progress", item_id, episode_id]);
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

    pub(crate) async fn episode_listening_device(
        &self,
        item_id: &str,
        episode_id: &str,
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
        let url = self.url(&[
            "api",
            "me",
            "item",
            "listening-sessions",
            item_id,
            episode_id,
        ]);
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

    /// Parses a remote RSS podcast feed via Audiobookshelf (`POST /api/podcasts/feed`).
    /// Requires admin permissions on the Audiobookshelf server.
    pub async fn fetch_podcast_feed(&self, feed_url: &str) -> Result<RssFeedPreview> {
        let trimmed = feed_url.trim();
        let url = self.url(&["api", "podcasts", "feed"]);
        let resp: Value = self
            .json("POST", url, Some(json!({ "rssFeed": trimmed })))
            .await?;
        parse_feed_preview(&resp, trimmed)
    }

    /// Searches the podcast directory via Audiobookshelf (`GET /api/search/podcast`).
    pub async fn search_podcast_directory(&self, term: &str) -> Result<Vec<PodcastSearchResult>> {
        let mut url = self.url(&["api", "search", "podcast"]);
        url.query_pairs_mut().append_pair("term", term.trim());
        self.json("GET", url, None).await
    }

    /// Creates a podcast subscription in the specified ABS podcast library & folder.
    /// Requires admin permissions on the Audiobookshelf server.
    pub async fn create_podcast(
        &self,
        library_id: &str,
        folder_id: &str,
        folder_path: &str,
        feed: &RssFeedPreview,
        auto_download_episodes: bool,
    ) -> Result<PodcastShow> {
        let url = self.url(&["api", "podcasts"]);
        let folder_name = sanitize_folder_name(&feed.title);
        let path = format!("{}/{folder_name}", folder_path.trim_end_matches('/'));
        let body = json!({
            "libraryId": library_id,
            "folderId": folder_id,
            "path": path,
            "media": {
                "metadata": {
                    "title": feed.title,
                    "author": feed.author,
                    "description": feed.description,
                    "feedUrl": feed.feed_url,
                    "imageUrl": feed.image_url,
                    "genres": feed.genres,
                    "language": feed.language,
                    "type": feed.podcast_type,
                },
                "autoDownloadEpisodes": auto_download_episodes,
            }
        });
        let item: PodcastItemRaw = self.json("POST", url, Some(body)).await?;
        Ok(item.into_show())
    }

    /// Queues RSS episodes for download onto the Audiobookshelf server (`POST /api/podcasts/:id/download-episodes`).
    pub async fn download_podcast_episodes(
        &self,
        item_id: &str,
        episodes: Vec<Value>,
    ) -> Result<()> {
        if episodes.is_empty() {
            return Ok(());
        }
        let url = self.url(&["api", "podcasts", item_id, "download-episodes"]);
        self.bytes("POST", url, Some(Value::Array(episodes)), JSON_LIMIT)
            .await?;
        Ok(())
    }

    /// Checks a podcast's RSS feed for new episodes and downloads up to `limit` on ABS.
    pub async fn check_new_podcast_episodes(&self, item_id: &str, limit: usize) -> Result<usize> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            episodes: Vec<Value>,
        }
        let mut url = self.url(&["api", "podcasts", item_id, "checknew"]);
        url.query_pairs_mut()
            .append_pair("limit", &limit.max(1).to_string());
        let resp: Response = self.json("GET", url, None).await?;
        Ok(resp.episodes.len())
    }

    /// Lists server-side episode downloads currently queued or active for `item_id`.
    pub async fn fetch_episode_downloads(
        &self,
        item_id: &str,
    ) -> Result<Vec<ServerEpisodeDownload>> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            downloads: Vec<ServerEpisodeDownload>,
        }
        let url = self.url(&["api", "podcasts", item_id, "downloads"]);
        let resp: Response = self.json("GET", url, None).await?;
        Ok(resp.downloads)
    }
}

fn parse_feed_preview(resp: &Value, fallback_url: &str) -> Result<RssFeedPreview> {
    let podcast = resp
        .get("podcast")
        .ok_or_else(|| Error::Message("Unexpected Audiobookshelf podcast feed response.".into()))?;
    let meta = podcast
        .get("metadata")
        .ok_or_else(|| Error::Message("Podcast feed is missing metadata.".into()))?;
    let str_field = |obj: &Value, key: &str| -> String {
        obj.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let title = {
        let t = str_field(meta, "title");
        if t.is_empty() {
            "Untitled podcast".into()
        } else {
            t
        }
    };
    let author = str_field(meta, "author");
    let description = {
        let plain = str_field(meta, "descriptionPlain");
        if !plain.is_empty() {
            plain
        } else {
            plain_description(str_field(meta, "description"))
        }
    };
    let feed_url = {
        let u = str_field(meta, "feedUrl");
        if u.is_empty() {
            fallback_url.to_owned()
        } else {
            u
        }
    };
    let image_url = meta
        .get("image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let genres = meta
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let language = str_field(meta, "language");
    let podcast_type = meta
        .get("type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let episodes = podcast
        .get("episodes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|ep| {
                    let ep_title = str_field(ep, "title");
                    let subtitle = str_field(ep, "subtitle");
                    let pub_date = str_field(ep, "pubDate");
                    let duration = parse_duration_value(ep.get("duration"));
                    Some(RssEpisodePreview {
                        title: if ep_title.is_empty() {
                            "Untitled episode".into()
                        } else {
                            ep_title
                        },
                        subtitle,
                        pub_date,
                        duration,
                        raw: ep.clone(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(RssFeedPreview {
        title,
        author,
        description,
        feed_url,
        image_url,
        genres,
        language,
        podcast_type,
        episodes,
    })
}

fn parse_duration_value(val: Option<&Value>) -> Option<f64> {
    match val? {
        Value::Number(n) => n.as_f64().filter(|d| *d > 0.0),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(secs) = trimmed.parse::<f64>() {
                return (secs > 0.0).then_some(secs);
            }
            let parts: Vec<f64> = trimmed
                .split(':')
                .filter_map(|p| p.trim().parse::<f64>().ok())
                .collect();
            match parts.as_slice() {
                [m, s] => Some(m * 60.0 + s),
                [h, m, s] => Some(h * 3600.0 + m * 60.0 + s),
                _ => None,
            }
            .filter(|d| *d > 0.0)
        }
        _ => None,
    }
}

fn sanitize_folder_name(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        "podcast".into()
    } else {
        trimmed.to_owned()
    }
}

fn extract_year(pub_date: &str) -> String {
    for token in pub_date.split(|c: char| !c.is_ascii_digit()) {
        if token.len() == 4 && (token.starts_with("19") || token.starts_with("20")) {
            return token.to_owned();
        }
    }
    String::new()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PodcastItemRaw {
    id: String,
    #[serde(default)]
    added_at: u64,
    media: PodcastMediaRaw,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PodcastMediaRaw {
    metadata: PodcastMetadataRaw,
    cover_path: Option<String>,
    num_episodes: Option<usize>,
    #[serde(default)]
    episodes: Vec<PodcastEpisodeRaw>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PodcastMetadataRaw {
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    feed_url: Option<String>,
    image_url: Option<String>,
    language: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PodcastEpisodeRaw {
    id: String,
    library_item_id: Option<String>,
    #[serde(default)]
    season: Option<String>,
    #[serde(default)]
    episode: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    published_at: Option<u64>,
    #[serde(default)]
    added_at: Option<u64>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    chapters: Vec<Chapter>,
    audio_track: Option<EpisodeTrackRaw>,
    audio_file: Option<EpisodeAudioFileRaw>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EpisodeTrackRaw {
    content_url: String,
    #[serde(default)]
    start_offset: f64,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    mime_type: String,
    metadata: Option<EpisodeFileMetaRaw>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EpisodeAudioFileRaw {
    #[serde(default)]
    ino: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    mime_type: Option<String>,
    metadata: Option<EpisodeFileMetaRaw>,
}

#[derive(Deserialize)]
struct EpisodeFileMetaRaw {
    #[serde(default)]
    size: u64,
}

impl PodcastItemRaw {
    fn into_show(self) -> PodcastShow {
        let item_id = self.id;
        let meta = self.media.metadata;
        let mut episodes: Vec<PodcastEpisode> = self
            .media
            .episodes
            .into_iter()
            .map(|ep| ep.into_episode(&item_id))
            .collect();
        episodes.sort_by(|a, b| {
            b.published_at
                .cmp(&a.published_at)
                .then_with(|| b.added_at.cmp(&a.added_at))
                .then_with(|| a.title.cmp(&b.title))
        });
        let num_episodes = self.media.num_episodes.unwrap_or(episodes.len());
        PodcastShow {
            id: item_id,
            title: meta
                .title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Untitled podcast".into()),
            author: meta.author.unwrap_or_default(),
            description: plain_description(meta.description.unwrap_or_default()),
            genres: meta.genres,
            language: meta.language.unwrap_or_default(),
            feed_url: meta.feed_url.filter(|s| !s.trim().is_empty()),
            image_url: meta.image_url.filter(|s| !s.trim().is_empty()),
            has_cover: self.media.cover_path.is_some_and(|p| !p.is_empty()),
            num_episodes,
            added_at: self.added_at,
            episodes,
        }
    }
}

impl PodcastEpisodeRaw {
    fn into_episode(self, parent_item_id: &str) -> PodcastEpisode {
        let library_item_id = self
            .library_item_id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| parent_item_id.to_owned());
        let track = if let Some(t) = self.audio_track {
            let size = t.metadata.map_or(self.size.unwrap_or(0), |m| m.size);
            Some(RemoteTrack {
                content_url: t.content_url,
                start_offset: t.start_offset,
                duration: t.duration,
                mime_type: t.mime_type,
                size,
            })
        } else if let Some(af) = self.audio_file.filter(|af| !af.ino.is_empty()) {
            let size = af.metadata.map_or(self.size.unwrap_or(0), |m| m.size);
            Some(RemoteTrack {
                content_url: format!("/api/items/{library_item_id}/file/{}", af.ino),
                start_offset: 0.0,
                duration: af.duration.or(self.duration).unwrap_or(0.0),
                mime_type: af.mime_type.unwrap_or_default(),
                size,
            })
        } else {
            None
        };
        let duration = self
            .duration
            .or_else(|| track.as_ref().map(|t| t.duration))
            .unwrap_or(0.0)
            .max(0.0);
        let size = self
            .size
            .or_else(|| track.as_ref().map(|t| t.size))
            .unwrap_or(0);
        PodcastEpisode {
            id: self.id,
            library_item_id,
            season: self.season.unwrap_or_default(),
            episode: self.episode.unwrap_or_default(),
            title: self.title.unwrap_or_default(),
            subtitle: self.subtitle.unwrap_or_default(),
            description: self.description.unwrap_or_default(),
            pub_date: self.pub_date.unwrap_or_default(),
            published_at: self.published_at.unwrap_or(0),
            added_at: self.added_at.unwrap_or(0),
            duration,
            size,
            chapters: self.chapters,
            track,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podcast_item_parses_parent_and_episode_ids_into_books() {
        let json = json!({
            "id": "li_pod_1",
            "addedAt": 1000,
            "media": {
                "coverPath": "/podcasts/show/cover.jpg",
                "numEpisodes": 2,
                "metadata": {
                    "title": "Rust Weekly",
                    "author": "Alice",
                    "description": "<p>Systems talk</p>",
                    "genres": ["Tech"],
                    "feedUrl": "http://127.0.0.1:9000/feed.xml",
                    "language": "en"
                },
                "episodes": [
                    {
                        "id": "ep_1",
                        "libraryItemId": "li_pod_1",
                        "title": "Episode 1",
                        "pubDate": "Mon, 15 Dec 2025 10:00:00 GMT",
                        "publishedAt": 2000,
                        "duration": 120.5,
                        "size": 4096,
                        "audioTrack": {
                            "contentUrl": "/api/items/li_pod_1/file/111",
                            "startOffset": 0.0,
                            "duration": 120.5,
                            "mimeType": "audio/mpeg",
                            "metadata": { "size": 4096 }
                        }
                    },
                    {
                        "id": "ep_2",
                        "title": "Episode 2 (metadata only)",
                        "publishedAt": 3000
                    }
                ]
            }
        });
        let raw: PodcastItemRaw = serde_json::from_value(json).unwrap();
        let show = raw.into_show();
        assert_eq!(show.episodes.len(), 2);
        assert!(!show.episodes[0].has_audio()); // sorted newest publishedAt first
        assert!(show.episodes[1].has_audio());
        let book = show.episodes[1].into_book(&show);
        assert_eq!(book.remote_id.as_deref(), Some("li_pod_1"));
        assert_eq!(book.episode_id.as_deref(), Some("ep_1"));
        assert_eq!(book.year, "2025");
        assert!(!book.ebook_only);
    }

    #[test]
    fn feed_preview_parses_string_and_numeric_durations() {
        let resp = json!({
            "podcast": {
                "metadata": {
                    "title": "Local Feed",
                    "author": "Host",
                    "descriptionPlain": "Hello",
                    "categories": ["News"],
                    "feedUrl": "http://127.0.0.1:8080/rss.xml",
                    "language": "en"
                },
                "episodes": [
                    { "title": "First", "duration": "01:30", "enclosure": { "url": "http://127.0.0.1:8080/1.mp3" } },
                    { "title": "Second", "duration": 45, "enclosure": { "url": "http://127.0.0.1:8080/2.mp3" } }
                ]
            }
        });
        let preview = parse_feed_preview(&resp, "http://fallback").unwrap();
        assert_eq!(preview.title, "Local Feed");
        assert_eq!(preview.episodes.len(), 2);
        assert_eq!(preview.episodes[0].duration, Some(90.0));
        assert_eq!(preview.episodes[1].duration, Some(45.0));
    }
}
