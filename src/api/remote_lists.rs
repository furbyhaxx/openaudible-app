use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, JSON_LIMIT, Result};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub enum RemoteListKind {
    Collection,
    #[default]
    Playlist,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RemoteItemRef {
    pub library_item_id: String,
    #[serde(default)]
    pub episode_id: Option<String>,
}

impl RemoteItemRef {
    pub fn book(library_item_id: impl Into<String>) -> Self {
        Self {
            library_item_id: library_item_id.into(),
            episode_id: None,
        }
    }

    pub fn episode(library_item_id: impl Into<String>, episode_id: impl Into<String>) -> Self {
        Self {
            library_item_id: library_item_id.into(),
            episode_id: Some(episode_id.into()),
        }
    }

    fn to_playlist_json(&self) -> Value {
        match &self.episode_id {
            Some(ep) => json!({"libraryItemId": self.library_item_id, "episodeId": ep}),
            None => json!({"libraryItemId": self.library_item_id}),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ApiRemoteListItem {
    pub library_item_id: String,
    pub episode_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub duration: f64,
    pub has_cover: bool,
    pub available_on_server: bool,
}

#[derive(Clone, Debug)]
pub struct ApiRemoteList {
    pub id: String,
    pub library_id: String,
    pub kind: RemoteListKind,
    pub name: String,
    pub description: String,
    pub last_update: u64,
    pub items: Vec<ApiRemoteListItem>,
}

impl Client {
    pub async fn fetch_library_collections(&self, library_id: &str) -> Result<Vec<ApiRemoteList>> {
        #[derive(Deserialize)]
        struct Page {
            results: Vec<ApiCollection>,
            total: Option<usize>,
        }
        let mut out = Vec::new();
        for page in 0..50 {
            let mut url = self.url(&["api", "libraries", library_id, "collections"]);
            url.query_pairs_mut()
                .append_pair("limit", "100")
                .append_pair("page", &page.to_string());
            let resp: Page = self.json("GET", url, None).await?;
            let count = resp.results.len();
            out.extend(resp.results.into_iter().map(ApiCollection::into_list));
            if count < 100 || resp.total.is_some_and(|total| out.len() >= total) {
                return Ok(out);
            }
        }
        Ok(out)
    }

    pub async fn fetch_library_playlists(&self, library_id: &str) -> Result<Vec<ApiRemoteList>> {
        #[derive(Deserialize)]
        struct Page {
            results: Vec<ApiPlaylist>,
            total: Option<usize>,
        }
        let mut out = Vec::new();
        for page in 0..50 {
            let mut url = self.url(&["api", "libraries", library_id, "playlists"]);
            url.query_pairs_mut()
                .append_pair("limit", "100")
                .append_pair("page", &page.to_string());
            let resp: Page = self.json("GET", url, None).await?;
            let count = resp.results.len();
            out.extend(resp.results.into_iter().map(ApiPlaylist::into_list));
            if count < 100 || resp.total.is_some_and(|total| out.len() >= total) {
                return Ok(out);
            }
        }
        Ok(out)
    }

    pub async fn fetch_remote_list(&self, kind: RemoteListKind, id: &str) -> Result<ApiRemoteList> {
        match kind {
            RemoteListKind::Collection => {
                let col: ApiCollection = self
                    .json("GET", self.url(&["api", "collections", id]), None)
                    .await?;
                Ok(col.into_list())
            }
            RemoteListKind::Playlist => {
                let pl: ApiPlaylist = self
                    .json("GET", self.url(&["api", "playlists", id]), None)
                    .await?;
                Ok(pl.into_list())
            }
        }
    }

    pub async fn create_remote_list(
        &self,
        kind: RemoteListKind,
        library_id: &str,
        name: &str,
        items: &[RemoteItemRef],
    ) -> Result<ApiRemoteList> {
        match kind {
            RemoteListKind::Collection => {
                let books: Vec<&str> = items
                    .iter()
                    .filter(|item| item.episode_id.is_none())
                    .map(|item| item.library_item_id.as_str())
                    .collect();
                let col: ApiCollection = self
                    .json(
                        "POST",
                        self.url(&["api", "collections"]),
                        Some(json!({
                            "libraryId": library_id,
                            "name": name,
                            "books": books,
                        })),
                    )
                    .await?;
                Ok(col.into_list())
            }
            RemoteListKind::Playlist => {
                let payload: Vec<Value> =
                    items.iter().map(RemoteItemRef::to_playlist_json).collect();
                let pl: ApiPlaylist = self
                    .json(
                        "POST",
                        self.url(&["api", "playlists"]),
                        Some(json!({
                            "libraryId": library_id,
                            "name": name,
                            "items": payload,
                        })),
                    )
                    .await?;
                Ok(pl.into_list())
            }
        }
    }

    pub async fn update_remote_list(
        &self,
        kind: RemoteListKind,
        id: &str,
        name: &str,
        items: &[RemoteItemRef],
    ) -> Result<ApiRemoteList> {
        match kind {
            RemoteListKind::Collection => {
                let books: Vec<&str> = items
                    .iter()
                    .filter(|item| item.episode_id.is_none())
                    .map(|item| item.library_item_id.as_str())
                    .collect();
                let col: ApiCollection = self
                    .json(
                        "PATCH",
                        self.url(&["api", "collections", id]),
                        Some(json!({
                            "name": name,
                            "books": books,
                        })),
                    )
                    .await?;
                Ok(col.into_list())
            }
            RemoteListKind::Playlist => {
                let payload: Vec<Value> =
                    items.iter().map(RemoteItemRef::to_playlist_json).collect();
                let pl: ApiPlaylist = self
                    .json(
                        "PATCH",
                        self.url(&["api", "playlists", id]),
                        Some(json!({
                            "name": name,
                            "items": payload,
                        })),
                    )
                    .await?;
                Ok(pl.into_list())
            }
        }
    }

    pub async fn batch_add_remote_list_items(
        &self,
        kind: RemoteListKind,
        id: &str,
        items: &[RemoteItemRef],
    ) -> Result<ApiRemoteList> {
        match kind {
            RemoteListKind::Collection => {
                let books: Vec<&str> = items
                    .iter()
                    .filter(|item| item.episode_id.is_none())
                    .map(|item| item.library_item_id.as_str())
                    .collect();
                let col: ApiCollection = self
                    .json(
                        "POST",
                        self.url(&["api", "collections", id, "batch", "add"]),
                        Some(json!({ "books": books })),
                    )
                    .await?;
                Ok(col.into_list())
            }
            RemoteListKind::Playlist => {
                let payload: Vec<Value> =
                    items.iter().map(RemoteItemRef::to_playlist_json).collect();
                let pl: ApiPlaylist = self
                    .json(
                        "POST",
                        self.url(&["api", "playlists", id, "batch", "add"]),
                        Some(json!({ "items": payload })),
                    )
                    .await?;
                Ok(pl.into_list())
            }
        }
    }

    pub async fn batch_remove_remote_list_items(
        &self,
        kind: RemoteListKind,
        id: &str,
        items: &[RemoteItemRef],
    ) -> Result<ApiRemoteList> {
        match kind {
            RemoteListKind::Collection => {
                let books: Vec<&str> = items
                    .iter()
                    .filter(|item| item.episode_id.is_none())
                    .map(|item| item.library_item_id.as_str())
                    .collect();
                let col: ApiCollection = self
                    .json(
                        "POST",
                        self.url(&["api", "collections", id, "batch", "remove"]),
                        Some(json!({ "books": books })),
                    )
                    .await?;
                Ok(col.into_list())
            }
            RemoteListKind::Playlist => {
                let payload: Vec<Value> =
                    items.iter().map(RemoteItemRef::to_playlist_json).collect();
                let pl: ApiPlaylist = self
                    .json(
                        "POST",
                        self.url(&["api", "playlists", id, "batch", "remove"]),
                        Some(json!({ "items": payload })),
                    )
                    .await?;
                Ok(pl.into_list())
            }
        }
    }

    pub async fn delete_remote_list(&self, kind: RemoteListKind, id: &str) -> Result<()> {
        let segment = match kind {
            RemoteListKind::Collection => "collections",
            RemoteListKind::Playlist => "playlists",
        };
        self.bytes("DELETE", self.url(&["api", segment, id]), None, JSON_LIMIT)
            .await?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiCollection {
    id: String,
    library_id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    books: Vec<ApiItem>,
    #[serde(default)]
    last_update: u64,
}

impl ApiCollection {
    fn into_list(self) -> ApiRemoteList {
        ApiRemoteList {
            id: self.id,
            library_id: self.library_id,
            kind: RemoteListKind::Collection,
            name: self.name,
            description: self.description.unwrap_or_default(),
            last_update: self.last_update,
            items: self
                .books
                .into_iter()
                .map(ApiItem::into_list_item)
                .collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiPlaylist {
    id: String,
    library_id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    items: Vec<ApiPlaylistItem>,
    #[serde(default)]
    last_update: u64,
}

impl ApiPlaylist {
    fn into_list(self) -> ApiRemoteList {
        ApiRemoteList {
            id: self.id,
            library_id: self.library_id,
            kind: RemoteListKind::Playlist,
            name: self.name,
            description: self.description.unwrap_or_default(),
            last_update: self.last_update,
            items: self
                .items
                .into_iter()
                .map(ApiPlaylistItem::into_list_item)
                .collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiPlaylistItem {
    library_item_id: String,
    #[serde(default)]
    episode_id: Option<String>,
    #[serde(default)]
    library_item: Option<ApiItem>,
    #[serde(default)]
    episode: Option<ApiEpisode>,
}

impl ApiPlaylistItem {
    fn into_list_item(self) -> ApiRemoteListItem {
        let item_ok = self
            .library_item
            .as_ref()
            .is_some_and(|item| !item.is_missing && !item.is_invalid);
        let has_cover = self
            .library_item
            .as_ref()
            .and_then(|item| item.media.as_ref())
            .and_then(|media| media.cover_path.as_ref())
            .is_some_and(|path| !path.is_empty());
        let parent_title = self
            .library_item
            .as_ref()
            .and_then(|item| item.media.as_ref())
            .and_then(|media| media.metadata.title.clone())
            .unwrap_or_default();
        let parent_author = self
            .library_item
            .as_ref()
            .and_then(|item| item.media.as_ref())
            .and_then(|media| media.metadata.author_name.clone())
            .unwrap_or_default();
        let parent_duration = self
            .library_item
            .as_ref()
            .and_then(|item| item.media.as_ref())
            .and_then(|media| media.duration)
            .unwrap_or(0.0);

        if let Some(ep_id) = self.episode_id {
            let ep_ok = self.episode.is_some();
            let (title, subtitle, duration) = match self.episode {
                Some(ep) => (
                    ep.title.unwrap_or_else(|| "Episode".into()),
                    if parent_title.is_empty() {
                        ep.subtitle.unwrap_or_default()
                    } else {
                        parent_title
                    },
                    ep.duration.unwrap_or(0.0).max(0.0),
                ),
                None => (parent_title, parent_author, 0.0),
            };
            ApiRemoteListItem {
                library_item_id: self.library_item_id,
                episode_id: Some(ep_id),
                title,
                subtitle,
                duration,
                has_cover,
                available_on_server: item_ok && ep_ok,
            }
        } else {
            ApiRemoteListItem {
                library_item_id: self.library_item_id,
                episode_id: None,
                title: parent_title,
                subtitle: parent_author,
                duration: parent_duration.max(0.0),
                has_cover,
                available_on_server: item_ok,
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiItem {
    id: String,
    #[serde(default)]
    is_missing: bool,
    #[serde(default)]
    is_invalid: bool,
    #[serde(default)]
    media: Option<ApiMedia>,
}

impl ApiItem {
    fn into_list_item(self) -> ApiRemoteListItem {
        let available_on_server = !self.is_missing && !self.is_invalid;
        let (title, subtitle, duration, has_cover) = match self.media {
            Some(media) => (
                media.metadata.title.unwrap_or_default(),
                media.metadata.author_name.unwrap_or_default(),
                media.duration.unwrap_or(0.0).max(0.0),
                media.cover_path.is_some_and(|p| !p.is_empty()),
            ),
            None => (String::new(), String::new(), 0.0, false),
        };
        ApiRemoteListItem {
            library_item_id: self.id,
            episode_id: None,
            title,
            subtitle,
            duration,
            has_cover,
            available_on_server,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiMedia {
    #[serde(default)]
    metadata: ApiMetadata,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    cover_path: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiMetadata {
    title: Option<String>,
    author_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiEpisode {
    title: Option<String>,
    subtitle: Option<String>,
    duration: Option<f64>,
}
