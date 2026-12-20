use std::collections::HashMap;

use hobel::{TextEdit, Tx};
use serde_json::Value;

use super::State;
use super::storage::background;
use crate::api::{
    Client, PodcastSearchResult, PodcastShow, RssFeedPreview, ServerEpisodeDownload,
    UserCapabilities,
};
use crate::model::{Book, LibraryFolder, Route};
use crate::sources::{ServerSourceConfig, tag_server_book};
use crate::state::OnboardingStep;

#[derive(Default)]
pub struct PodcastState {
    /// Podcast shows keyed by server `source_id`.
    pub shows: HashMap<String, Vec<PodcastShow>>,
    /// Per-source user capabilities reported by ABS on sign-in or authorize.
    pub capabilities: HashMap<String, UserCapabilities>,
    /// Library folders keyed by server `source_id`, used when creating podcast subscriptions.
    pub folders: HashMap<String, Vec<LibraryFolder>>,
    /// Active server-side episode downloads keyed by `"{source_id}:{show_id}"`.
    pub server_downloads: HashMap<String, Vec<ServerEpisodeDownload>>,
    /// Show currently refreshing (`"{source_id}:{show_id}"`).
    pub loading_show: Option<String>,
    pub subscribe: SubscribePodcastState,
}

pub struct SubscribePodcastState {
    pub open: bool,
    pub source_id: Option<String>,
    pub feed_url: TextEdit,
    pub search_query: TextEdit,
    pub busy: bool,
    pub status_msg: Option<String>,
    pub error: Option<String>,
    pub search_results: Vec<PodcastSearchResult>,
    pub preview: Option<RssFeedPreview>,
    pub selected_episodes: Vec<bool>,
    pub auto_download: bool,
    seq: u64,
}

impl Default for SubscribePodcastState {
    fn default() -> Self {
        Self {
            open: false,
            source_id: None,
            feed_url: TextEdit::new(""),
            search_query: TextEdit::new(""),
            busy: false,
            status_msg: None,
            error: None,
            search_results: Vec::new(),
            preview: None,
            selected_episodes: Vec::new(),
            auto_download: false,
            seq: 0,
        }
    }
}

impl PodcastState {
    pub fn cover_target(&self, key: &str) -> Option<(String, String)> {
        let (source_id, show_id) = key.split_once(':')?;
        if show_id.contains(':') {
            return None;
        }
        let show = self
            .shows
            .get(source_id)?
            .iter()
            .find(|show| show.id == show_id)?;
        show.has_cover
            .then(|| (source_id.to_owned(), show.id.clone()))
    }
}

impl State {
    pub fn podcast_sources(&self) -> Vec<&ServerSourceConfig> {
        self.server_sources
            .iter()
            .filter(|s| s.enabled && s.media_type == "podcast")
            .collect()
    }

    pub fn has_podcast_sources(&self) -> bool {
        self.server_sources
            .iter()
            .any(|s| s.media_type == "podcast")
    }

    pub fn can_manage_podcasts(&self, source_id: &str) -> bool {
        self.podcasts
            .capabilities
            .get(source_id)
            .is_some_and(|c| c.is_admin)
    }

    pub fn can_manage_any_podcast(&self) -> bool {
        self.podcast_sources()
            .into_iter()
            .any(|s| self.can_manage_podcasts(&s.id))
    }

    pub fn can_download_from(&self, source_id: &str) -> bool {
        self.source_allows_download(source_id)
            && self
                .podcasts
                .capabilities
                .get(source_id)
                .is_none_or(|c| c.can_download)
    }

    pub fn podcast_shows_all(&self) -> Vec<(&str, &str, &PodcastShow)> {
        let mut out = Vec::new();
        for src in &self.server_sources {
            if !src.enabled || src.media_type != "podcast" {
                continue;
            }
            if let Some(shows) = self.podcasts.shows.get(&src.id) {
                for show in shows {
                    out.push((src.id.as_str(), src.name.as_str(), show));
                }
            }
        }
        out
    }

    pub fn podcast_show(&self, source_id: &str, show_id: &str) -> Option<&PodcastShow> {
        self.podcasts
            .shows
            .get(source_id)?
            .iter()
            .find(|show| show.id == show_id)
    }

    pub fn podcast_recent_episodes(&self, limit: usize) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(idx, book)| book.is_episode().then_some(idx))
            .collect();
        indices.sort_by(|&a, &b| {
            self.books[b]
                .added_at
                .cmp(&self.books[a].added_at)
                .then_with(|| self.books[a].title.cmp(&self.books[b].title))
        });
        indices.truncate(limit);
        indices
    }

    pub(crate) fn remove_source_podcasts(&mut self, source_id: &str) {
        self.podcasts.shows.remove(source_id);
        self.podcasts.capabilities.remove(source_id);
        self.podcasts.folders.remove(source_id);
        let prefix = format!("{source_id}:");
        self.podcasts
            .server_downloads
            .retain(|k, _| !k.starts_with(&prefix));
        if self.podcasts.subscribe.source_id.as_deref() == Some(source_id) {
            self.podcasts.subscribe.source_id = None;
            self.podcasts.subscribe.preview = None;
            self.podcasts.subscribe.selected_episodes.clear();
            self.podcasts.subscribe.busy = false;
            self.podcasts.subscribe.seq += 1;
        }
    }

    /// Reconstructs show summaries from downloaded episode manifests when starting offline.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn ensure_offline_shows(&mut self) {
        for srv in &self.server_sources {
            if !srv.enabled || srv.media_type != "podcast" {
                continue;
            }
            if self
                .podcasts
                .shows
                .get(&srv.id)
                .is_some_and(|shows| !shows.is_empty())
            {
                continue;
            }
            let Some(books) = self.source_books.get(&srv.id) else {
                continue;
            };
            let mut by_show: HashMap<String, Vec<&Book>> = HashMap::new();
            for book in books {
                if book.is_episode()
                    && let Some(show_id) = &book.remote_id
                {
                    by_show.entry(show_id.clone()).or_default().push(book);
                }
            }
            if by_show.is_empty() {
                continue;
            }
            let mut shows = Vec::with_capacity(by_show.len());
            for (show_id, episodes) in by_show {
                let first = episodes[0];
                let title = if first.narrator.is_empty() {
                    first.author.clone()
                } else {
                    first.narrator.clone()
                };
                let mapped: Vec<crate::api::PodcastEpisode> = episodes
                    .iter()
                    .map(|b| crate::api::PodcastEpisode {
                        id: b.episode_id.clone().unwrap_or_default(),
                        library_item_id: show_id.clone(),
                        season: String::new(),
                        episode: String::new(),
                        title: b.title.clone(),
                        subtitle: String::new(),
                        description: b.description.clone(),
                        pub_date: b.year.clone(),
                        published_at: b.added_at,
                        added_at: b.added_at,
                        duration: b.duration,
                        size: 0,
                        chapters: b.chapters.clone(),
                        track: Some(crate::downloads::RemoteTrack {
                            content_url: String::new(),
                            start_offset: 0.0,
                            duration: b.duration,
                            mime_type: String::new(),
                            size: 0,
                        }),
                    })
                    .collect();
                shows.push(PodcastShow {
                    id: show_id,
                    title: if title.is_empty() {
                        "Podcast".into()
                    } else {
                        title
                    },
                    author: first.author.clone(),
                    description: String::new(),
                    genres: first.genres.clone(),
                    language: first.language.clone(),
                    feed_url: None,
                    image_url: None,
                    has_cover: first.has_cover,
                    num_episodes: mapped.len(),
                    added_at: first.added_at,
                    episodes: mapped,
                });
            }
            self.podcasts.shows.insert(srv.id.clone(), shows);
        }
    }

    pub fn open_podcast_show(&mut self, source_id: String, show_id: String, tx: &mut Tx) {
        self.active_dialog = None;
        self.select_mode = false;
        self.selected_books.clear();
        self.nav
            .push(Route::PodcastShow(source_id.clone(), show_id.clone()));
        self.refresh_podcast_show(&source_id, &show_id, tx);
    }

    pub fn refresh_podcast_show(&mut self, source_id: &str, show_id: &str, _tx: &mut Tx) {
        if !self.network_status.online() {
            return;
        }
        let Some(client) = self.client_for(source_id) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let key = format!("{source_id}:{show_id}");
        self.podcasts.loading_show = Some(key.clone());
        let source_id = source_id.to_owned();
        let show_id = show_id.to_owned();
        let attempt = self.connection_seq;
        background("podcast-show", async move {
            let detail = client.fetch_podcast_detail(&show_id).await;
            let downloads = client
                .fetch_episode_downloads(&show_id)
                .await
                .unwrap_or_default();
            handle.update_if(move |state, tx| {
                if state.connection_seq != attempt {
                    return false;
                }
                if state.podcasts.loading_show.as_deref() == Some(&key) {
                    state.podcasts.loading_show = None;
                }
                if !state
                    .server_sources
                    .iter()
                    .any(|s| s.id == source_id && s.enabled)
                {
                    return false;
                }
                state.podcasts.server_downloads.insert(key, downloads);
                match detail {
                    Ok(show) => state.apply_podcast_show(&source_id, show),
                    Err(err) => state.toast(err.to_string(), tx),
                }
                true
            });
        });
    }

    fn apply_podcast_show(&mut self, source_id: &str, show: PodcastShow) {
        let source_name = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let show_id = show.id.clone();
        let new_books: Vec<Book> = show
            .episodes
            .iter()
            .filter(|ep| ep.has_audio())
            .map(|ep| {
                let mut book = tag_server_book(ep.into_book(&show), source_id, &source_name);
                self.restore_position(&mut book);
                book
            })
            .collect();
        let list = self.source_books.entry(source_id.to_owned()).or_default();
        list.retain(|b| b.remote_id.as_deref() != Some(&show_id));
        list.extend(new_books);
        let shows = self.podcasts.shows.entry(source_id.to_owned()).or_default();
        if let Some(slot) = shows.iter_mut().find(|s| s.id == show_id) {
            *slot = show;
        } else {
            shows.push(show);
        }
        self.rebuild_merged_catalog();
    }

    pub fn check_new_podcast_episodes(&mut self, source_id: &str, show_id: &str, tx: &mut Tx) {
        if !self.can_manage_podcasts(source_id) {
            self.toast(crate::t!("podcast.permission_admin"), tx);
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(source_id), self.handle.clone()) else {
            self.toast(crate::t!("toast.sign_in_reconnect"), tx);
            return;
        };
        let source_id = source_id.to_owned();
        let show_id = show_id.to_owned();
        let attempt = self.connection_seq;
        self.toast(crate::t!("podcast.checking_episodes"), tx);
        background("podcast-checknew", async move {
            let result = client.check_new_podcast_episodes(&show_id, 3).await;
            handle.update_if(move |state, tx| {
                if state.connection_seq != attempt {
                    return false;
                }
                match result {
                    Ok(count) => {
                        state.toast(crate::tp!("podcast.queued_episodes", count), tx);
                        state.refresh_podcast_show(&source_id, &show_id, tx);
                    }
                    Err(err) => state.toast(err.to_string(), tx),
                }
                true
            });
        });
    }

    pub fn toggle_subscribe_panel(&mut self) {
        let open = !self.podcasts.subscribe.open;
        self.podcasts.subscribe.open = open;
        self.podcasts.subscribe.error = None;
        if open {
            self.ensure_subscribe_source();
        }
    }

    pub fn open_onboarding_podcast_subscribe(&mut self) {
        self.ensure_subscribe_source();
        self.podcasts.subscribe.error = None;
        self.onboarding.step = OnboardingStep::SubscribePodcast;
    }

    fn ensure_subscribe_source(&mut self) {
        let current_valid = self
            .podcasts
            .subscribe
            .source_id
            .as_deref()
            .is_some_and(|id| {
                self.server_sources
                    .iter()
                    .any(|s| s.id == id && s.enabled && s.media_type == "podcast")
            });
        if !current_valid {
            let picked = self
                .podcast_sources()
                .into_iter()
                .find(|s| self.can_manage_podcasts(&s.id))
                .or_else(|| self.podcast_sources().into_iter().next())
                .map(|s| s.id.clone());
            self.podcasts.subscribe.source_id = picked;
        }
    }

    pub fn select_subscribe_source(&mut self, source_id: String) {
        self.podcasts.subscribe.source_id = Some(source_id);
        self.podcasts.subscribe.error = None;
    }

    pub fn toggle_subscribe_episode(&mut self, index: usize) {
        if let Some(flag) = self.podcasts.subscribe.selected_episodes.get_mut(index) {
            *flag = !*flag;
        }
    }

    pub fn toggle_subscribe_auto_download(&mut self) {
        self.podcasts.subscribe.auto_download = !self.podcasts.subscribe.auto_download;
    }

    pub fn search_podcast_directory(&mut self, _tx: &mut Tx) {
        if self.podcasts.subscribe.busy {
            return;
        }
        self.ensure_subscribe_source();
        let term = self.podcasts.subscribe.search_query.text.trim().to_owned();
        if term.is_empty() {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.enter_search").into());
            return;
        }
        let Some(source_id) = self.podcasts.subscribe.source_id.clone() else {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.no_podcast_source").into());
            return;
        };
        let (Some(client), Some(handle)) = (self.client_for(&source_id), self.handle.clone())
        else {
            self.podcasts.subscribe.error = Some(crate::t!("toast.sign_in_reconnect").into());
            return;
        };
        self.podcasts.subscribe.seq += 1;
        let seq = self.podcasts.subscribe.seq;
        self.podcasts.subscribe.busy = true;
        self.podcasts.subscribe.error = None;
        self.podcasts.subscribe.status_msg = Some(crate::t!("podcast.searching_directory").into());
        background("podcast-dir-search", async move {
            let result = client.search_podcast_directory(&term).await;
            handle.update_if(move |state, _| {
                if state.podcasts.subscribe.seq != seq {
                    return false;
                }
                state.podcasts.subscribe.busy = false;
                state.podcasts.subscribe.status_msg = None;
                match result {
                    Ok(hits) => state.podcasts.subscribe.search_results = hits,
                    Err(err) => state.podcasts.subscribe.error = Some(err.to_string()),
                }
                true
            });
        });
    }

    pub fn pick_podcast_search_result(&mut self, index: usize, tx: &mut Tx) {
        let Some(hit) = self.podcasts.subscribe.search_results.get(index) else {
            return;
        };
        if hit.feed_url.is_empty() {
            return;
        }
        self.podcasts.subscribe.feed_url = TextEdit::new(&hit.feed_url);
        self.fetch_podcast_feed(tx);
    }

    pub fn fetch_podcast_feed(&mut self, _tx: &mut Tx) {
        if self.podcasts.subscribe.busy {
            return;
        }
        self.ensure_subscribe_source();
        let feed_url = self.podcasts.subscribe.feed_url.text.trim().to_owned();
        if feed_url.is_empty() {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.enter_feed_url").into());
            return;
        }
        let Some(source_id) = self.podcasts.subscribe.source_id.clone() else {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.no_podcast_source").into());
            return;
        };
        if !self.can_manage_podcasts(&source_id) {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.permission_admin").into());
            return;
        }
        let (Some(client), Some(handle)) = (self.client_for(&source_id), self.handle.clone())
        else {
            self.podcasts.subscribe.error = Some(crate::t!("toast.sign_in_reconnect").into());
            return;
        };
        self.podcasts.subscribe.seq += 1;
        let seq = self.podcasts.subscribe.seq;
        self.podcasts.subscribe.busy = true;
        self.podcasts.subscribe.error = None;
        self.podcasts.subscribe.status_msg = Some(crate::t!("podcast.fetching_feed").into());
        background("podcast-feed", async move {
            let result = client.fetch_podcast_feed(&feed_url).await;
            handle.update_if(move |state, _| {
                if state.podcasts.subscribe.seq != seq {
                    return false;
                }
                state.podcasts.subscribe.busy = false;
                state.podcasts.subscribe.status_msg = None;
                match result {
                    Ok(preview) => {
                        let selected = preview
                            .episodes
                            .iter()
                            .enumerate()
                            .map(|(i, _)| i < 2)
                            .collect();
                        state.podcasts.subscribe.selected_episodes = selected;
                        state.podcasts.subscribe.preview = Some(preview);
                    }
                    Err(err) => state.podcasts.subscribe.error = Some(err.to_string()),
                }
                true
            });
        });
    }

    pub fn confirm_subscribe_podcast(&mut self, _tx: &mut Tx) {
        if self.podcasts.subscribe.busy {
            return;
        }
        self.ensure_subscribe_source();
        let Some(source_id) = self.podcasts.subscribe.source_id.clone() else {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.no_podcast_source").into());
            return;
        };
        if !self.can_manage_podcasts(&source_id) {
            self.podcasts.subscribe.error = Some(crate::t!("podcast.permission_admin").into());
            return;
        }
        let Some(preview) = self.podcasts.subscribe.preview.clone() else {
            return;
        };
        let Some(library_id) = self
            .server_sources
            .iter()
            .find(|s| s.id == source_id)
            .and_then(|s| s.library_id.clone())
        else {
            self.podcasts.subscribe.error = Some(crate::t!("settings.library_missing").into());
            return;
        };
        let folder = self
            .podcasts
            .folders
            .get(&source_id)
            .and_then(|f| f.first().cloned());
        let episodes_to_download: Vec<Value> = preview
            .episodes
            .iter()
            .zip(&self.podcasts.subscribe.selected_episodes)
            .filter(|(_, on)| **on)
            .map(|(ep, _)| ep.raw.clone())
            .collect();
        let auto_download = self.podcasts.subscribe.auto_download;
        let (Some(client), Some(handle)) = (self.client_for(&source_id), self.handle.clone())
        else {
            self.podcasts.subscribe.error = Some(crate::t!("toast.sign_in_reconnect").into());
            return;
        };
        self.podcasts.subscribe.seq += 1;
        let seq = self.podcasts.subscribe.seq;
        self.podcasts.subscribe.busy = true;
        self.podcasts.subscribe.error = None;
        self.podcasts.subscribe.status_msg = Some(crate::t!("podcast.subscribing").into());
        background("podcast-subscribe", async move {
            let result = subscribe_on_server(
                &client,
                &library_id,
                folder,
                &preview,
                episodes_to_download,
                auto_download,
            )
            .await;
            handle.update_if(move |state, tx| {
                if state.podcasts.subscribe.seq != seq {
                    return false;
                }
                state.podcasts.subscribe.busy = false;
                state.podcasts.subscribe.status_msg = None;
                match result {
                    Ok(show) => {
                        let title = show.title.clone();
                        state.apply_podcast_show(&source_id, show);
                        state.podcasts.subscribe.preview = None;
                        state.podcasts.subscribe.selected_episodes.clear();
                        state.podcasts.subscribe.feed_url = TextEdit::new("");
                        state.podcasts.subscribe.search_results.clear();
                        state.podcasts.subscribe.open = false;
                        if state.onboarding.open
                            && state.onboarding.step == OnboardingStep::SubscribePodcast
                        {
                            state.onboarding.step = OnboardingStep::Ready;
                        }
                        state.toast(crate::tf!("podcast.subscribed", "title" => title), tx);
                        state.refresh_server_source(&source_id, tx);
                    }
                    Err(err) => state.podcasts.subscribe.error = Some(err.to_string()),
                }
                true
            });
        });
    }
}

async fn subscribe_on_server(
    client: &Client,
    library_id: &str,
    cached_folder: Option<LibraryFolder>,
    preview: &RssFeedPreview,
    episodes_to_download: Vec<Value>,
    auto_download: bool,
) -> Result<PodcastShow, crate::api::Error> {
    let folder = match cached_folder {
        Some(folder) => folder,
        None => {
            let libraries = client.fetch_libraries().await?;
            libraries
                .into_iter()
                .find(|l| l.id == library_id)
                .and_then(|mut l| l.folders.drain(..).next())
                .ok_or_else(|| crate::api::Error::from(crate::t!("podcast.no_folder").to_owned()))?
        }
    };
    let show = client
        .create_podcast(
            library_id,
            &folder.id,
            &folder.full_path,
            preview,
            auto_download,
        )
        .await?;
    if !episodes_to_download.is_empty() {
        client
            .download_podcast_episodes(&show.id, episodes_to_download)
            .await?;
    }
    Ok(show)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::PodcastEpisode;
    use crate::model::{AppTab, Library, LibrarySubTab};
    use crate::state::onboarding::LibraryPurpose;

    fn sample_show(source_id: &str) -> (PodcastShow, Vec<Book>) {
        let ep1 = PodcastEpisode {
            id: "ep-1".into(),
            library_item_id: "li-show-1".into(),
            season: "1".into(),
            episode: "1".into(),
            title: "Pilot".into(),
            subtitle: String::new(),
            description: "First episode".into(),
            pub_date: "Mon, 15 Dec 2025 10:00:00 GMT".into(),
            published_at: 2000,
            added_at: 2000,
            duration: 600.0,
            size: 1234,
            chapters: Vec::new(),
            track: Some(crate::downloads::RemoteTrack {
                content_url: "/api/items/li-show-1/file/1".into(),
                start_offset: 0.0,
                duration: 600.0,
                mime_type: "audio/mpeg".into(),
                size: 1234,
            }),
        };
        let ep2 = PodcastEpisode {
            id: "ep-2".into(),
            library_item_id: "li-show-1".into(),
            season: "1".into(),
            episode: "2".into(),
            title: "Metadata only".into(),
            subtitle: String::new(),
            description: String::new(),
            pub_date: String::new(),
            published_at: 1000,
            added_at: 1000,
            duration: 300.0,
            size: 0,
            chapters: Vec::new(),
            track: None,
        };
        let show = PodcastShow {
            id: "li-show-1".into(),
            title: "Rust Radio".into(),
            author: "Jane Host".into(),
            description: "Systems stories".into(),
            genres: vec!["Tech".into()],
            language: "en".into(),
            feed_url: Some("http://127.0.0.1:9000/feed.xml".into()),
            image_url: None,
            has_cover: false,
            num_episodes: 2,
            added_at: 2000,
            episodes: vec![ep1.clone(), ep2],
        };
        let mut book = ep1.into_book(&show);
        book.source_id = source_id.to_owned();
        book.source_name = "Pod Server".into();
        book.id = format!("{source_id}:li-show-1:ep-1");
        (show, vec![book])
    }

    fn podcast_server_config(id: &str) -> ServerSourceConfig {
        ServerSourceConfig {
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            id: id.into(),
            name: "Pod Server".into(),
            server: "http://127.0.0.1:9999".into(),
            username: "listener".into(),
            library_id: Some("lib-pod".into()),
            library_name: Some("Podcasts".into()),
            media_type: "podcast".into(),
            enabled: true,
        }
    }

    #[test]
    fn permissions_and_disabled_sync_boundary_for_episodes() {
        let mut state = State::default();
        state.server_sources.push(podcast_server_config("srv-pod"));
        let (show, books) = sample_show("srv-pod");
        let ep_book = books[0].clone();
        state.podcasts.shows.insert("srv-pod".into(), vec![show]);
        state.source_books.insert("srv-pod".into(), books);
        state.rebuild_merged_catalog();

        assert!(!state.can_manage_podcasts("srv-pod"));
        assert!(state.can_download_from("srv-pod"));

        state.podcasts.capabilities.insert(
            "srv-pod".into(),
            UserCapabilities {
                is_admin: false,
                can_download: false,
                can_update: false,
                can_delete: false,
                can_upload: false,
            },
        );
        assert!(!state.can_manage_podcasts("srv-pod"));
        assert!(!state.can_download_from("srv-pod"));

        // Disabled sync boundary keeps episode progress strictly local without queuing network uploads.
        state.progress.saved.disabled = true;
        state.sync_explicit_progress(ep_book.id.clone(), 42.0, false);
        assert_eq!(state.unsent_positions("srv-pod"), 0);
        assert_eq!(state.book(&ep_book.id).map(|b| b.position), Some(42.0));
    }

    #[test]
    fn offline_shows_reconstructed_from_episode_books() {
        let mut state = State::default();
        state.server_sources.push(podcast_server_config("srv-pod"));
        let (_, books) = sample_show("srv-pod");
        state.source_books.insert("srv-pod".into(), books);
        state.ensure_offline_shows();
        let shows = state.podcast_shows_all();
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0].2.id, "li-show-1");
        assert_eq!(shows[0].2.episodes.len(), 1);
        assert_eq!(shows[0].2.episodes[0].id, "ep-1");
    }

    #[test]
    fn podcast_views_and_onboarding_render_cleanly() {
        let mut state = State::default();
        state.onboarding.open = false;
        state.server_sources.push(podcast_server_config("srv-pod"));
        state.podcasts.capabilities.insert(
            "srv-pod".into(),
            UserCapabilities {
                is_admin: true,
                can_download: true,
                can_update: true,
                can_delete: true,
                can_upload: true,
            },
        );
        let (show, books) = sample_show("srv-pod");
        state.podcasts.shows.insert("srv-pod".into(), vec![show]);
        state.source_books.insert("srv-pod".into(), books);
        state.rebuild_merged_catalog();
        state.select_tab(AppTab::Library);
        state.library_subtab = LibrarySubTab::Podcasts;

        let mut app = hobel::test::TestApp::phone(state, crate::spec().view);
        app.settle();
        app.key("podcast-show-srv-pod-li-show-1");
        app.key("podcast-open-subscribe");
        app.assert_a11y_guidelines();

        // Navigating into PodcastShow displays both playable and metadata-only episodes.
        app.tap_key("podcast-show-srv-pod-li-show-1");
        app.settle();
        app.key("podcast-check-new");
        app.key("book-srv-pod:li-show-1:ep-1");
        app.key("podcast-ep-unavail-ep-2");
        app.assert_a11y_guidelines();

        // Onboarding library picker separates audiobooks and podcasts, and Ready shows Podcasts CTA.
        let mut onb = State::default();
        onb.onboarding.open = true;
        onb.offer_libraries(
            LibraryPurpose::NewServer,
            "Lab".into(),
            crate::model::AuthSession {
                refresh_token: None,
                is_admin: Default::default(),
                server: "http://127.0.0.1:9999".into(),
                username: "qa-root".into(),
                token: "tok".into(),
            },
            crate::sources::ServerAuthKind::Password,
            vec![
                Library {
                    id: "lib-1".into(),
                    name: "Books".into(),
                    media_type: "book".into(),
                    folders: Vec::new(),
                },
                Library {
                    id: "lib-2".into(),
                    name: "Podcasts".into(),
                    media_type: "podcast".into(),
                    folders: Vec::new(),
                },
            ],
        );
        let mut onb_app = hobel::test::TestApp::phone(onb, crate::spec().view);
        onb_app.settle();
        onb_app.key("library-lib-1");
        onb_app.key("library-lib-2");
        onb_app.assert_a11y_guidelines();

        let mut ready = State::default();
        ready.onboarding.open = true;
        ready.onboarding.step = OnboardingStep::Ready;
        ready.server_sources.push(podcast_server_config("srv-pod"));
        ready.podcasts.capabilities.insert(
            "srv-pod".into(),
            UserCapabilities {
                is_admin: true,
                can_download: true,
                can_update: true,
                can_delete: true,
                can_upload: true,
            },
        );
        let mut ready_app = hobel::test::TestApp::phone(ready, crate::spec().view);
        ready_app.settle();
        ready_app.key("onboarding-podcasts-section");
        ready_app.key("ready-subscribe-podcast");
        ready_app.assert_a11y_guidelines();
        ready_app.tap_key("ready-subscribe-podcast");
        ready_app.settle();
        ready_app.key("podcast-feed-url");
        ready_app.assert_a11y_guidelines();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod live_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use crate::State;
    use crate::api::Client;
    use crate::downloads::{Store, fetch};
    use crate::sources::tag_server_book;

    fn build_silent_mp3(dest: &std::path::Path) -> Vec<u8> {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=mono",
                "-t",
                "4",
                "-c:a",
                "libmp3lame",
                "-b:a",
                "64k",
            ])
            .arg(dest)
            .status()
            .expect("ffmpeg must be available for podcast live fixture");
        assert!(status.success(), "ffmpeg failed to generate mp3");
        std::fs::read(dest).unwrap()
    }

    fn spawn_local_rss_server(
        gateway_ip: &str,
        title: &str,
        mp3_bytes: Vec<u8>,
    ) -> (String, Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind((gateway_ip, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://{gateway_ip}:{port}");
        let rss = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>{title}</title>
    <description>Private isolated feed for QA verification</description>
    <language>en</language>
    <itunes:author>QA Host</itunes:author>
    <item>
      <guid>qa-local-ep-1</guid>
      <title>QA Episode One</title>
      <description>First local episode</description>
      <pubDate>Mon, 15 Dec 2025 10:00:00 GMT</pubDate>
      <itunes:duration>00:00:04</itunes:duration>
      <enclosure url="{base}/ep1.mp3" length="{len}" type="audio/mpeg" />
    </item>
    <item>
      <guid>qa-local-ep-2</guid>
      <title>QA Episode Two</title>
      <description>Second local episode</description>
      <pubDate>Tue, 16 Dec 2025 10:00:00 GMT</pubDate>
      <itunes:duration>00:00:04</itunes:duration>
      <enclosure url="{base}/ep2.mp3" length="{len}" type="audio/mpeg" />
    </item>
  </channel>
</rss>"#,
            len = mp3_bytes.len()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let mp3 = Arc::new(mp3_bytes);
        let rss = Arc::new(rss.into_bytes());
        let handle = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, ctype, body): (&str, &str, &[u8]) =
                            if path.starts_with("/feed.xml") {
                                (
                                    "200 OK",
                                    "application/rss+xml; charset=utf-8",
                                    rss.as_slice(),
                                )
                            } else if path.starts_with("/ep1.mp3") || path.starts_with("/ep2.mp3") {
                                ("200 OK", "audio/mpeg", mp3.as_slice())
                            } else {
                                ("404 Not Found", "text/plain", b"not found")
                            };
                        let head = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("{base}/feed.xml"), stop, handle)
    }

    fn docker_gateway(container: &str) -> String {
        let out = Command::new("docker")
            .args([
                "inspect",
                "-f",
                "{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}",
                container,
            ])
            .output()
            .ok()
            .and_then(|o| o.status.success().then_some(o.stdout))
            .map(|s| String::from_utf8_lossy(&s).trim().to_owned())
            .unwrap_or_default();
        if out.is_empty() {
            "172.17.0.1".into()
        } else {
            out
        }
    }

    fn abs_admin_json(
        server: &str,
        token: &str,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Value {
        let url = format!("{}{}", server.trim_end_matches('/'), path);
        let auth = format!("Bearer {token}");
        let mut resp = match method {
            "GET" => ureq::get(&url)
                .header("Authorization", &auth)
                .call()
                .unwrap(),
            "POST" => ureq::post(&url)
                .header("Authorization", &auth)
                .header("Content-Type", "application/json")
                .send(serde_json::to_vec(body.unwrap_or(&json!({}))).unwrap())
                .unwrap(),
            _ => panic!("unsupported method {method}"),
        };
        let text = resp.body_mut().read_to_string().unwrap();
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }

    fn ensure_qa_podcast_library(
        server: &str,
        root_token: &str,
        run_dir: &std::path::Path,
    ) -> (String, String, String) {
        let pod_host_dir = run_dir.join("library").join("podcasts");
        std::fs::create_dir_all(&pod_host_dir).unwrap();

        let libs = abs_admin_json(server, root_token, "GET", "/api/libraries", None);
        let existing = libs["libraries"].as_array().and_then(|arr| {
            arr.iter().find(|l| {
                l["mediaType"].as_str() == Some("podcast")
                    && l["name"].as_str() == Some("QA Podcasts")
            })
        });
        let lib = if let Some(lib) = existing {
            lib.clone()
        } else {
            abs_admin_json(
                server,
                root_token,
                "POST",
                "/api/libraries",
                Some(&json!({
                    "name": "QA Podcasts",
                    "mediaType": "podcast",
                    "provider": "itunes",
                    "folders": [{ "fullPath": "/audiobooks/podcasts" }]
                })),
            )
        };
        let lib_id = lib["id"].as_str().unwrap().to_owned();
        let folder_id = lib["folders"][0]["id"].as_str().unwrap().to_owned();
        let folder_path = lib["folders"][0]["fullPath"].as_str().unwrap().to_owned();
        (lib_id, folder_id, folder_path)
    }

    #[test]
    fn live_private_podcast_subscription_browse_play_progress_and_download() {
        let Ok(server) = std::env::var("OPENAUDIBLE_TEST_SERVER") else {
            eprintln!(
                "Set OPENAUDIBLE_TEST_SERVER (from qa-lab.sh) to run live podcast verification."
            );
            return;
        };
        let (Ok(root_user), Ok(root_pass), Ok(run_dir)) = (
            std::env::var("OA_QA_ROOT_USERNAME"),
            std::env::var("OA_QA_ROOT_PASSWORD"),
            std::env::var("OA_QA_RUN_DIR"),
        ) else {
            eprintln!(
                "Set OA_QA_ROOT_USERNAME, OA_QA_ROOT_PASSWORD, and OA_QA_RUN_DIR from qa-lab.sh."
            );
            return;
        };
        let container = std::env::var("OA_QA_CONTAINER").unwrap_or_default();
        let gateway_ip = if container.is_empty() {
            "172.17.0.1".into()
        } else {
            docker_gateway(&container)
        };

        let tmp_root =
            PathBuf::from(&run_dir).join(format!("pod-live-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_root);
        std::fs::create_dir_all(&tmp_root).unwrap();
        let mp3_bytes = build_silent_mp3(&tmp_root.join("fixture.mp3"));
        let show_title = format!("QA Local Private Podcast {}", std::process::id());
        let (feed_url, stop_srv, srv_thread) =
            spawn_local_rss_server(&gateway_ip, &show_title, mp3_bytes);

        pollster::block_on(async {
            let root_account = Client::new(&server)
                .unwrap()
                .login(&root_user, &root_pass)
                .await
                .unwrap();
            assert!(root_account.capabilities.is_admin);
            assert!(root_account.capabilities.can_download);
            let root_client = Client::authorized(&root_account.session).unwrap();

            if let (Ok(user_a), Ok(pass_a)) = (
                std::env::var("OPENAUDIBLE_TEST_USERNAME"),
                std::env::var("OPENAUDIBLE_TEST_PASSWORD"),
            ) {
                let acc_a = Client::new(&server)
                    .unwrap()
                    .login(&user_a, &pass_a)
                    .await
                    .unwrap();
                assert!(!acc_a.capabilities.is_admin);
                let client_a = Client::authorized(&acc_a.session).unwrap();
                assert!(client_a.fetch_podcast_feed(&feed_url).await.is_err());
            }
            if let (Ok(user_ro), Ok(pass_ro)) = (
                std::env::var("OA_QA_READONLY_USERNAME"),
                std::env::var("OA_QA_READONLY_PASSWORD"),
            ) {
                let acc_ro = Client::new(&server)
                    .unwrap()
                    .login(&user_ro, &pass_ro)
                    .await
                    .unwrap();
                assert!(!acc_ro.capabilities.is_admin);
                assert!(!acc_ro.capabilities.can_download);
            }

            let (pod_lib_id, folder_id, folder_path) = ensure_qa_podcast_library(
                &server,
                &root_account.session.token,
                PathBuf::from(&run_dir).as_path(),
            );
            let libraries = root_client.fetch_libraries().await.unwrap();
            let book_lib = libraries.iter().find(|l| l.media_type == "book").unwrap();
            let book_items = root_client.fetch_library_items(&book_lib.id).await.unwrap();
            assert!(book_items.iter().all(|b| b.episode_id.is_none()));
            assert!(
                libraries
                    .iter()
                    .any(|l| l.id == pod_lib_id && l.media_type == "podcast")
            );

            let preview = root_client.fetch_podcast_feed(&feed_url).await.unwrap();
            assert_eq!(preview.title, show_title);
            assert_eq!(preview.episodes.len(), 2);

            let created = root_client
                .create_podcast(&pod_lib_id, &folder_id, &folder_path, &preview, false)
                .await
                .unwrap();
            let ep_raws = vec![preview.episodes[0].raw.clone()];
            root_client
                .download_podcast_episodes(&created.id, ep_raws)
                .await
                .unwrap();

            let deadline = Instant::now() + Duration::from_secs(30);
            let playable_ep = loop {
                let show = root_client.fetch_podcast_detail(&created.id).await.unwrap();
                if let Some(ep) = show.episodes.into_iter().find(|e| e.has_audio()) {
                    break ep;
                }
                assert!(
                    Instant::now() < deadline,
                    "ABS did not finish downloading local podcast episode within 30s"
                );
                std::thread::sleep(Duration::from_millis(400));
            };

            let (shows, ep_books) = root_client
                .fetch_podcast_catalog(&pod_lib_id)
                .await
                .unwrap();
            assert!(!shows.is_empty());
            assert!(!ep_books.is_empty());
            let ep_book = ep_books
                .iter()
                .find(|b| b.episode_id.as_deref() == Some(&playable_ep.id))
                .expect("episode book present in catalog");
            assert_eq!(ep_book.remote_id.as_deref(), Some(created.id.as_str()));
            assert!(ep_book.is_episode());
            assert!(!ep_book.ebook_only);

            let detail = root_client
                .fetch_episode_detail(&created.id, &playable_ep.id)
                .await
                .unwrap();
            assert_eq!(detail.remote_id.as_deref(), Some(created.id.as_str()));
            assert_eq!(detail.episode_id.as_deref(), Some(playable_ep.id.as_str()));

            let play = root_client
                .start_episode_play_session(&created.id, &playable_ep.id)
                .await
                .unwrap();
            assert!(!play.audio_tracks.is_empty());
            let stream = root_client
                .stream(&play.audio_tracks[0].content_url)
                .unwrap();
            assert!(!stream.url.is_empty());

            root_client
                .sync_episode_progress(
                    &created.id,
                    &playable_ep.id,
                    2.25,
                    detail.duration.max(4.0),
                    Some(false),
                )
                .await
                .unwrap();
            let refreshed_acc = Client::new(&server)
                .unwrap()
                .login(&root_user, &root_pass)
                .await
                .unwrap();
            let mut tagged = tag_server_book(detail.clone(), "srv-pod", "QA Podcasts");
            refreshed_acc.apply_progress(&mut tagged);
            assert!(
                (tagged.position - 2.25).abs() < 0.2,
                "expected synced episode position ~2.25, got {}",
                tagged.position
            );

            let (chapters, tracks) = root_client
                .fetch_episode_tracks(&created.id, &playable_ep.id)
                .await
                .unwrap();
            assert!(!tracks.is_empty() && tracks[0].size > 0);
            let mut dl_book = tag_server_book(detail, "srv-pod", "QA Podcasts");
            dl_book.chapters = chapters;
            let store = Store::at(&tmp_root.join("store"));
            assert!(store.track_book(&dl_book, &tracks, true, 1));
            let (part, dest) = store.part_and_final(&dl_book.id, 0).unwrap();
            let stream = root_client.stream(&tracks[0].content_url).unwrap();
            let cancel = AtomicBool::new(false);
            let size = fetch(
                &stream.url,
                &stream.authorization,
                &part,
                &dest,
                &cancel,
                |_, _| {},
            )
            .unwrap();
            assert_eq!(size, tracks[0].size);
            store.finish_track(&dl_book.id, 0, size).unwrap();
            assert!(store.is_complete(&dl_book.id));

            let _ = root_client
                .check_new_podcast_episodes(&created.id, 10)
                .await
                .unwrap();

            let mut app_state = State::default();
            app_state.progress.saved.disabled = true;
            assert!(!app_state.progress_sync_enabled());
        });

        stop_srv.store(true, Ordering::Release);
        let _ = srv_thread.join();
        let _ = std::fs::remove_dir_all(&tmp_root);
    }
}
