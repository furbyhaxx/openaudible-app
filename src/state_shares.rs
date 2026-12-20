use std::collections::HashMap;

use hobel::{TextEdit, Tx};
use url::Url;

use super::storage::background;
use super::{ActiveDialog, State};
use crate::api::{
    COVER_LIMIT, Client, ItemRssFeed, ItemShareInfo, PublicShare, ShareExpiry, fetch_public_bytes,
    fetch_public_share, fetch_rss_feed, parse_public_share_target, parse_rss_target, sanitize_slug,
    status_error, url_has_no_secret,
};
use crate::model::now_ms;
use crate::sources::SourceKind;

/// Duration preset for creating a new public share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShareExpiryOption {
    OneHour,
    #[default]
    OneDay,
    SevenDays,
    Never,
}

impl ShareExpiryOption {
    pub const ALL: [Self; 4] = [Self::OneHour, Self::OneDay, Self::SevenDays, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::OneHour => crate::t!("shares.expiry_1h"),
            Self::OneDay => crate::t!("shares.expiry_24h"),
            Self::SevenDays => crate::t!("shares.expiry_7d"),
            Self::Never => crate::t!("shares.expiry_never"),
        }
    }

    pub fn into_api(self) -> ShareExpiry {
        match self {
            Self::OneHour => ShareExpiry::OneHour,
            Self::OneDay => ShareExpiry::OneDay,
            Self::SevenDays => ShareExpiry::SevenDays,
            Self::Never => ShareExpiry::Never,
        }
    }
}

/// Pending destructive/public-exposure action awaiting explicit user confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareConfirm {
    CreatePublicShare,
    RevokePublicShare,
    OpenRssFeed,
    CloseRssFeed,
}

pub struct SharesState {
    pub book_id: Option<String>,
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub info: Option<ItemShareInfo>,
    pub is_admin: bool,
    pub slug_input: TextEdit,
    pub expiry: ShareExpiryOption,
    pub downloadable: bool,
    pub rss_slug_input: TextEdit,
    pub rss_prevent_indexing: bool,
    pub confirm: Option<ShareConfirm>,
    pub open_link_input: TextEdit,
    pub open_link_busy: bool,
    pub open_link_error: Option<String>,
    pub cached: HashMap<String, ItemShareInfo>,
    pub(crate) seq: u64,
    pub(crate) play_seq: u64,
    pub(crate) active_source: Option<String>,
}

impl Default for SharesState {
    fn default() -> Self {
        Self {
            book_id: None,
            loading: false,
            busy: false,
            error: None,
            info: None,
            is_admin: false,
            slug_input: TextEdit::new(""),
            expiry: ShareExpiryOption::default(),
            downloadable: false,
            rss_slug_input: TextEdit::new(""),
            rss_prevent_indexing: true,
            confirm: None,
            open_link_input: TextEdit::new(""),
            open_link_busy: false,
            open_link_error: None,
            cached: HashMap::new(),
            seq: 0,
            play_seq: 0,
            active_source: None,
        }
    }
}

fn cache_key(source_id: &str, remote_id: &str) -> String {
    format!("{source_id}:{remote_id}")
}

fn default_slug(title: &str, remote_id: &str) -> String {
    let base = sanitize_slug(title);
    let suffix: String = remote_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(6)
        .collect();
    let mut slug = if base.is_empty() {
        "book".to_owned()
    } else {
        base.chars().take(28).collect()
    };
    while slug.ends_with('-') || slug.ends_with('_') {
        slug.pop();
    }
    if !suffix.is_empty() {
        slug.push('-');
        slug.push_str(&suffix.to_ascii_lowercase());
    }
    slug
}

impl State {
    /// Returns `(source_id, remote_id, private_item_url)` when the book maps to an ABS item.
    pub fn server_share_target(&self, id: &str) -> Option<(String, String, String)> {
        let server_book = self.server_copies.get(id).or_else(|| {
            self.book(id)
                .filter(|b| b.source_kind == SourceKind::Server)
        })?;
        let remote_id = server_book.remote_id.clone()?;
        let srv = self
            .server_sources
            .iter()
            .find(|s| s.id == server_book.source_id)?;
        let client = Client::new(&srv.server).ok()?;
        let url = client.private_item_url(&remote_id);
        url_has_no_secret(&url).then_some((server_book.source_id.clone(), remote_id, url))
    }

    pub fn private_share_link(&self, id: &str) -> Option<String> {
        self.server_share_target(id).map(|(_, _, url)| url)
    }

    pub fn open_share_dialog(&mut self, id: &str, _tx: &mut Tx) {
        let Some(book) = self.book(id).cloned() else {
            return;
        };
        self.shares.seq += 1;
        let attempt = self.shares.seq;
        self.shares.book_id = Some(id.to_owned());
        self.shares.error = None;
        self.shares.confirm = None;
        self.shares.busy = false;
        self.shares.loading = false;
        self.shares.downloadable = false;
        self.shares.rss_prevent_indexing = true;

        let Some((source_id, remote_id, _)) = self.server_share_target(id) else {
            self.shares.active_source = None;
            self.shares.info = None;
            self.shares.is_admin = false;
            self.active_dialog = Some(ActiveDialog::ShareBook(id.to_owned()));
            return;
        };

        self.shares.active_source = Some(source_id.clone());
        let suggested = default_slug(&book.title, &remote_id);
        self.shares.slug_input = TextEdit::new(&suggested);
        self.shares.rss_slug_input = TextEdit::new(&format!("{suggested}-rss"));

        let key = cache_key(&source_id, &remote_id);
        let mut cached = self.shares.cached.get(&key).cloned();
        if let Some(info) = cached.as_mut() {
            info.prune_expired(now_ms());
        }
        let session_admin = self
            .server_sessions
            .get(&source_id)
            .is_some_and(|s| s.is_admin);
        self.shares.is_admin = cached
            .as_ref()
            .map_or(session_admin, |c| c.is_admin || session_admin);
        self.shares.info = cached;
        self.active_dialog = Some(ActiveDialog::ShareBook(id.to_owned()));

        if !self.network_status.online() {
            return;
        }
        let Some(client) = self.client_for(&source_id) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.shares.loading = true;
        if !background("share-info", async move {
            let result = client.fetch_item_share_info(&remote_id).await;
            handle.update_if(move |state, _| {
                if state.shares.seq != attempt {
                    return false;
                }
                state.shares.loading = false;
                if state.client_for(&source_id).is_none() {
                    return true;
                }
                match result {
                    Ok(mut info) => {
                        info.prune_expired(now_ms());
                        state.shares.is_admin = info.is_admin;
                        if let Some(session) = state.server_sessions.get_mut(&source_id) {
                            session.is_admin = info.is_admin;
                        }
                        state.shares.cached.insert(key, info.clone());
                        state.shares.info = Some(info);
                        state.shares.error = None;
                        state.save_preferences();
                    }
                    Err(err) => {
                        if err == status_error(401) {
                            state.credential_errors.insert(source_id.clone());
                            state.shares.error = Some(crate::t!("shares.sign_in_required").into());
                        } else {
                            state.shares.error = Some(err.to_string());
                        }
                    }
                }
                true
            });
        }) {
            self.shares.loading = false;
            self.shares.error = Some(crate::t!("shares.request_failed").into());
        }
    }

    pub fn close_share_dialog(&mut self) {
        self.shares.seq += 1;
        self.shares.loading = false;
        self.shares.busy = false;
        self.shares.confirm = None;
        self.shares.error = None;
        self.shares.open_link_error = None;
        self.active_dialog = None;
    }

    pub fn open_public_link_dialog(&mut self) {
        self.shares.open_link_error = None;
        self.active_dialog = Some(ActiveDialog::OpenShareLink);
    }

    pub fn share_private_link(&mut self, id: &str, tx: &mut Tx) {
        let Some(book) = self.book(id) else { return };
        let mut text = if book.author.is_empty() {
            book.title.clone()
        } else {
            format!("{} — {}", book.title, book.author)
        };
        if let Some(link) = self.private_share_link(id) {
            text.push('\n');
            text.push_str(&link);
        }
        self.share_or_copy_text(text, crate::t!("shares.toast_private_copied"), tx);
    }

    pub fn share_public_link(&mut self, tx: &mut Tx) {
        let Some(share) = self
            .shares
            .info
            .as_ref()
            .and_then(|info| info.public_share.as_ref())
            .filter(|s| !s.is_expired(now_ms()))
        else {
            self.toast(crate::t!("shares.share_unavailable"), tx);
            return;
        };
        let url = share.url.clone();
        if !url_has_no_secret(&url) {
            self.toast(crate::t!("shares.invalid_request"), tx);
            return;
        }
        self.share_or_copy_text(url, crate::t!("shares.toast_public_copied"), tx);
    }

    pub fn share_rss_link(&mut self, tx: &mut Tx) {
        let Some(feed) = self
            .shares
            .info
            .as_ref()
            .and_then(|info| info.rss_feed.as_ref())
        else {
            self.toast(crate::t!("shares.rss_unavailable"), tx);
            return;
        };
        let url = feed.feed_url.clone();
        if !url_has_no_secret(&url) {
            self.toast(crate::t!("shares.invalid_request"), tx);
            return;
        }
        self.share_or_copy_text(url, crate::t!("shares.toast_rss_copied"), tx);
    }

    pub fn set_share_expiry(&mut self, expiry: ShareExpiryOption) {
        self.shares.expiry = expiry;
        self.shares.confirm = None;
    }

    pub fn toggle_share_downloadable(&mut self) {
        self.shares.downloadable = !self.shares.downloadable;
        self.shares.confirm = None;
    }

    pub fn toggle_rss_prevent_indexing(&mut self) {
        self.shares.rss_prevent_indexing = !self.shares.rss_prevent_indexing;
        self.shares.confirm = None;
    }

    pub fn request_share_confirm(&mut self, confirm: ShareConfirm) {
        self.shares.error = None;
        match confirm {
            ShareConfirm::CreatePublicShare => {
                if sanitize_slug(&self.shares.slug_input.text).is_empty() {
                    self.shares.error = Some(crate::t!("shares.invalid_slug").into());
                    return;
                }
            }
            ShareConfirm::OpenRssFeed => {
                if sanitize_slug(&self.shares.rss_slug_input.text).is_empty() {
                    self.shares.error = Some(crate::t!("shares.invalid_slug").into());
                    return;
                }
            }
            ShareConfirm::RevokePublicShare | ShareConfirm::CloseRssFeed => {}
        }
        self.shares.confirm = Some(confirm);
    }

    pub fn cancel_share_confirm(&mut self) {
        self.shares.confirm = None;
    }

    pub fn confirm_share_action(&mut self, tx: &mut Tx) {
        let Some(action) = self.shares.confirm.take() else {
            return;
        };
        let Some(book_id) = self.shares.book_id.clone() else {
            return;
        };
        let Some((source_id, remote_id, _)) = self.server_share_target(&book_id) else {
            self.shares.error = Some(crate::t!("shares.local_only_desc").into());
            return;
        };
        if !self.network_status.online() {
            self.shares.error = Some(crate::t!("shares.offline").into());
            return;
        }
        let Some(client) = self.client_for(&source_id) else {
            self.shares.error = Some(crate::t!("shares.sign_in_required").into());
            return;
        };
        if !self.shares.is_admin {
            self.shares.error = Some(crate::t!("shares.admin_required").into());
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };

        let key = cache_key(&source_id, &remote_id);
        let media_item_id = self
            .shares
            .info
            .as_ref()
            .and_then(|i| i.media_item_id.clone());
        let share_id = self
            .shares
            .info
            .as_ref()
            .and_then(|i| i.public_share.as_ref().map(|s| s.id.clone()));
        let feed_id = self
            .shares
            .info
            .as_ref()
            .and_then(|i| i.rss_feed.as_ref().map(|f| f.id.clone()));
        let slug = sanitize_slug(&self.shares.slug_input.text);
        let expires_at_ms = self.shares.expiry.into_api().expires_at_ms(now_ms());
        let downloadable = self.shares.downloadable;
        let rss_slug = sanitize_slug(&self.shares.rss_slug_input.text);
        let prevent_indexing = self.shares.rss_prevent_indexing;

        enum OpResult {
            ShareCreated(PublicShare),
            ShareRevoked,
            RssOpened(ItemRssFeed),
            RssClosed,
        }

        self.shares.seq += 1;
        let attempt = self.shares.seq;
        self.shares.busy = true;
        self.shares.error = None;

        if !background("share-mutate", async move {
            let result: Result<OpResult, crate::api::Error> = match action {
                ShareConfirm::CreatePublicShare => {
                    async {
                        let media_id = match media_item_id {
                            Some(id) => id,
                            None => client
                                .fetch_item_share_info(&remote_id)
                                .await?
                                .media_item_id
                                .ok_or_else(|| {
                                    crate::api::Error::from(
                                        crate::t!("shares.invalid_request").to_owned(),
                                    )
                                })?,
                        };
                        client
                            .create_public_share(&media_id, &slug, expires_at_ms, downloadable)
                            .await
                            .map(OpResult::ShareCreated)
                    }
                    .await
                }
                ShareConfirm::RevokePublicShare => match share_id {
                    Some(id) => client
                        .revoke_public_share(&id)
                        .await
                        .map(|()| OpResult::ShareRevoked),
                    None => Ok(OpResult::ShareRevoked),
                },
                ShareConfirm::OpenRssFeed => client
                    .open_rss_feed(&remote_id, &rss_slug, prevent_indexing)
                    .await
                    .map(OpResult::RssOpened),
                ShareConfirm::CloseRssFeed => match feed_id {
                    Some(id) => client
                        .close_rss_feed(&id)
                        .await
                        .map(|()| OpResult::RssClosed),
                    None => Ok(OpResult::RssClosed),
                },
            };

            handle.update_if(move |state, tx| {
                if state.shares.seq != attempt {
                    return false;
                }
                state.shares.busy = false;
                if state.client_for(&source_id).is_none() {
                    return true;
                }
                match result {
                    Ok(op) => {
                        let info = state.shares.info.get_or_insert_with(ItemShareInfo::default);
                        info.is_admin = true;
                        let toast_key = match op {
                            OpResult::ShareCreated(share) => {
                                info.public_share = Some(share);
                                crate::t!("shares.toast_share_created")
                            }
                            OpResult::ShareRevoked => {
                                info.public_share = None;
                                crate::t!("shares.toast_share_revoked")
                            }
                            OpResult::RssOpened(feed) => {
                                info.rss_feed = Some(feed);
                                crate::t!("shares.toast_rss_opened")
                            }
                            OpResult::RssClosed => {
                                info.rss_feed = None;
                                crate::t!("shares.toast_rss_closed")
                            }
                        };
                        let snapshot = info.clone();
                        state.shares.cached.insert(key, snapshot);
                        state.save_preferences();
                        state.toast(toast_key, tx);
                    }
                    Err(err) => {
                        if err == status_error(401) {
                            state.credential_errors.insert(source_id.clone());
                            state.shares.error = Some(crate::t!("shares.sign_in_required").into());
                        } else {
                            state.shares.error = Some(err.to_string());
                        }
                    }
                }
                true
            });
        }) {
            self.shares.busy = false;
            self.shares.error = Some(crate::t!("shares.request_failed").into());
            self.toast(crate::t!("shares.request_failed"), tx);
        }
    }

    pub fn play_active_public_share(&mut self, tx: &mut Tx) {
        let Some(url) = self
            .shares
            .info
            .as_ref()
            .and_then(|i| i.public_share.as_ref())
            .filter(|s| !s.is_expired(now_ms()))
            .map(|s| s.url.clone())
        else {
            self.shares.error = Some(crate::t!("shares.share_unavailable").into());
            return;
        };
        self.play_public_share_url(&url, tx);
    }

    pub fn play_active_rss_feed(&mut self, tx: &mut Tx) {
        let Some(url) = self
            .shares
            .info
            .as_ref()
            .and_then(|i| i.rss_feed.as_ref())
            .map(|f| f.feed_url.clone())
        else {
            self.shares.error = Some(crate::t!("shares.rss_unavailable").into());
            return;
        };
        self.play_rss_feed_url(&url, tx);
    }

    pub fn open_public_link_from_input(&mut self, tx: &mut Tx) {
        let raw = self.shares.open_link_input.text.trim().to_owned();
        if raw.is_empty() {
            self.shares.open_link_error = Some(crate::t!("shares.invalid_public_url").into());
            return;
        }
        if !self.try_open_public_url(&raw, tx) {
            self.shares.open_link_error = Some(crate::t!("shares.invalid_public_url").into());
        }
    }

    pub fn try_open_public_url(&mut self, raw_url: &str, tx: &mut Tx) -> bool {
        if parse_public_share_target(raw_url).is_some() {
            self.play_public_share_url(raw_url, tx);
            return true;
        }
        if parse_rss_target(raw_url).is_some() {
            self.play_rss_feed_url(raw_url, tx);
            return true;
        }
        false
    }

    /// Streams an unauthenticated public share (`/share/<slug>`) without any account token.
    pub fn play_public_share_url(&mut self, raw_url: &str, tx: &mut Tx) {
        let Some((base, slug)) = parse_public_share_target(raw_url) else {
            self.shares.open_link_error = Some(crate::t!("shares.invalid_public_url").into());
            self.toast(crate::t!("shares.invalid_public_url"), tx);
            return;
        };
        if !self.network_status.online() {
            let msg: String = crate::t!("shares.offline").into();
            self.shares.error = Some(msg.clone());
            self.shares.open_link_error = Some(msg.clone());
            self.toast(msg, tx);
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.cancel_play_request();
        self.shares.play_seq += 1;
        let attempt = self.shares.play_seq;
        let play_attempt = self.play_seq;
        self.shares.open_link_busy = true;
        self.shares.open_link_error = None;
        self.shares.busy = true;

        if !background("play-public-share", async move {
            let res = fetch_public_share(&base, &slug).await;
            let cover = match &res {
                Ok(loaded) => match &loaded.cover_url {
                    Some(cov) => Url::parse(cov)
                        .ok()
                        .and_then(|u| Some((u, loaded.cookie.clone())))
                        .map(|(u, c)| (u, c)),
                    None => None,
                },
                Err(_) => None,
            };
            let cover_bytes = match cover {
                Some((url, cookie)) => fetch_public_bytes(&url, cookie.as_deref(), COVER_LIMIT)
                    .await
                    .ok(),
                None => None,
            };
            handle.update_if(move |state, tx| {
                if state.shares.play_seq != attempt || state.play_seq != play_attempt {
                    return false;
                }
                state.shares.open_link_busy = false;
                state.shares.busy = false;
                match res {
                    Ok(loaded) => {
                        let id = loaded.book.id.clone();
                        match state.player.play_public_stream(
                            loaded.book,
                            loaded.tracks,
                            loaded.cookie,
                            None,
                            tx.clock(),
                        ) {
                            Ok(()) => {
                                if let Some(bytes) = cover_bytes {
                                    state.store_cover(id, bytes);
                                }
                                state.active_dialog = None;
                                state.open_player();
                                state.playback_changed(tx);
                            }
                            Err(err) => {
                                let msg = err.to_string();
                                state.shares.error = Some(msg.clone());
                                state.shares.open_link_error = Some(msg.clone());
                                state.toast(msg, tx);
                            }
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if err
                            == crate::api::Error::from(
                                crate::t!("shares.share_unavailable").to_owned(),
                            )
                            && let Some(info) = state.shares.info.as_mut()
                        {
                            info.public_share = None;
                        }
                        state.shares.error = Some(msg.clone());
                        state.shares.open_link_error = Some(msg.clone());
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.shares.open_link_busy = false;
            self.shares.busy = false;
            self.toast(crate::t!("shares.request_failed"), tx);
        }
    }

    /// Streams an unauthenticated RSS feed (`/feed/<slug>`) without any account token.
    pub fn play_rss_feed_url(&mut self, raw_url: &str, tx: &mut Tx) {
        let Some(feed_url) = parse_rss_target(raw_url) else {
            self.shares.open_link_error = Some(crate::t!("shares.invalid_public_url").into());
            self.toast(crate::t!("shares.invalid_public_url"), tx);
            return;
        };
        if !self.network_status.online() {
            let msg: String = crate::t!("shares.offline").into();
            self.shares.error = Some(msg.clone());
            self.shares.open_link_error = Some(msg.clone());
            self.toast(msg, tx);
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.cancel_play_request();
        self.shares.play_seq += 1;
        let attempt = self.shares.play_seq;
        let play_attempt = self.play_seq;
        self.shares.open_link_busy = true;
        self.shares.open_link_error = None;
        self.shares.busy = true;

        if !background("play-rss-feed", async move {
            let res = fetch_rss_feed(&feed_url).await;
            let cover_url = res
                .as_ref()
                .ok()
                .and_then(|loaded| loaded.cover_url.as_deref())
                .and_then(|u| Url::parse(u).ok());
            let cover_bytes = match cover_url {
                Some(url) => fetch_public_bytes(&url, None, COVER_LIMIT).await.ok(),
                None => None,
            };
            handle.update_if(move |state, tx| {
                if state.shares.play_seq != attempt || state.play_seq != play_attempt {
                    return false;
                }
                state.shares.open_link_busy = false;
                state.shares.busy = false;
                match res {
                    Ok(loaded) => {
                        let id = loaded.book.id.clone();
                        match state.player.play_public_stream(
                            loaded.book,
                            loaded.tracks,
                            None,
                            None,
                            tx.clock(),
                        ) {
                            Ok(()) => {
                                if let Some(bytes) = cover_bytes {
                                    state.store_cover(id, bytes);
                                }
                                state.active_dialog = None;
                                state.open_player();
                                state.playback_changed(tx);
                            }
                            Err(err) => {
                                let msg = err.to_string();
                                state.shares.error = Some(msg.clone());
                                state.shares.open_link_error = Some(msg.clone());
                                state.toast(msg, tx);
                            }
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if err
                            == crate::api::Error::from(
                                crate::t!("shares.rss_unavailable").to_owned(),
                            )
                            && let Some(info) = state.shares.info.as_mut()
                        {
                            info.rss_feed = None;
                        }
                        state.shares.error = Some(msg.clone());
                        state.shares.open_link_error = Some(msg.clone());
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.shares.open_link_busy = false;
            self.shares.busy = false;
            self.toast(crate::t!("shares.request_failed"), tx);
        }
    }

    pub(super) fn invalidate_shares_for_source(&mut self, source_id: &str) {
        self.shares.play_seq += 1;
        if self.shares.active_source.as_deref() == Some(source_id) {
            self.shares.seq += 1;
            self.shares.loading = false;
            self.shares.busy = false;
            self.shares.confirm = None;
        }
    }

    pub(super) fn clear_source_shares(&mut self, source_id: &str) {
        self.invalidate_shares_for_source(source_id);
        let prefix = format!("{source_id}:");
        self.shares.cached.retain(|k, _| !k.starts_with(&prefix));
        if self.shares.active_source.as_deref() == Some(source_id) {
            self.shares.info = None;
            self.shares.is_admin = false;
            if matches!(self.active_dialog, Some(ActiveDialog::ShareBook(_))) {
                self.shares.error = Some(crate::t!("shares.sign_in_required").into());
            }
        }
        self.save_preferences();
    }

    pub fn format_share_expiry(&self, expires_at_ms: Option<u64>) -> String {
        let Some(exp) = expires_at_ms else {
            return crate::t!("shares.no_expiry").into();
        };
        let now = now_ms();
        if exp <= now {
            return crate::t!("shares.expired").into();
        }
        let mins = (exp - now) / 60_000;
        if mins < 60 {
            crate::tf!("shares.expires_minutes", "count" => mins.max(1))
        } else if mins < 60 * 48 {
            crate::tf!("shares.expires_hours", "count" => (mins / 60).max(1))
        } else {
            crate::tf!("shares.expires_days", "count" => (mins / (60 * 24)).max(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use hobel::test::{By, TestApp};

    use super::*;
    use crate::api::{Error, ShareExpiry};
    use crate::i18n::LanguageMode;
    use crate::model::{AuthSession, Book, demo_books};
    use crate::sources::{ServerSourceConfig, SourceKind};
    use crate::spec;

    fn server_state(is_admin: bool) -> (State, String) {
        let mut state = State::default();
        state.onboarding.open = false;
        state.server_sources.push(ServerSourceConfig {
            auth_kind: crate::sources::ServerAuthKind::Password,
            user_context: None,
            media_type: "book".into(),
            id: "srv-1".into(),
            name: "QA ABS".into(),
            server: "http://127.0.0.1:21872".into(),
            username: if is_admin { "qa-root" } else { "qa-a" }.into(),
            library_id: Some("lib-1".into()),
            library_name: Some("QA Audiobooks".into()),
            enabled: true,
        });
        state.server_sessions.insert(
            "srv-1".into(),
            AuthSession {
                refresh_token: None,
                server: "http://127.0.0.1:21872".into(),
                username: if is_admin { "qa-root" } else { "qa-a" }.into(),
                token: "test-secret-token".into(),
                is_admin,
            },
        );
        let mut book = demo_books().remove(0);
        book.id = "srv-1:item-1".into();
        book.source_id = "srv-1".into();
        book.source_name = "QA ABS".into();
        book.source_kind = SourceKind::Server;
        book.remote_id = Some("item-1".into());
        let id = book.id.clone();
        state.source_books.insert("srv-1".into(), vec![book]);
        state.rebuild_merged_catalog();
        (state, id)
    }

    #[test]
    fn ui_book_options_opens_share_dialog_and_enforces_boundaries_and_a11y() {
        let (mut state, id) = server_state(true);
        state.shares.cached.insert(
            "srv-1:item-1".into(),
            ItemShareInfo {
                media_item_id: Some("media-1".into()),
                public_share: None,
                rss_feed: None,
                is_admin: true,
            },
        );
        state.active_dialog = Some(ActiveDialog::BookMenu(id.clone()));

        let mut app = TestApp::phone(state, spec().view);
        app.settle();
        app.tap_key("bm-share");
        app.settle();
        app.key("share-book-dialog-dialog");
        app.key("share-book-sheet");
        app.key("share-private-section");
        app.key("share-public-section");
        app.key("share-rss-section");
        app.assert_a11y_guidelines();

        let priv_url = app.state().private_share_link(&id).unwrap();
        assert_eq!(priv_url, "http://127.0.0.1:21872/item/item-1");
        assert!(!priv_url.contains("test-secret-token"));

        app.tap_key("share-create-public");
        app.settle();
        app.key("share-confirm-box");
        app.key("share-confirm-action");
        app.assert_a11y_guidelines();
        app.tap_key("share-cancel-confirm");
        app.settle();
        assert!(app.find_key("share-confirm-box").is_none());

        app.runtime_mut().update(|s, _| {
            s.shares.info = Some(ItemShareInfo {
                media_item_id: Some("media-1".into()),
                public_share: Some(PublicShare {
                    id: "sh-1".into(),
                    media_item_id: "media-1".into(),
                    slug: "public-one".into(),
                    url: "http://127.0.0.1:21872/share/public-one".into(),
                    expires_at_ms: Some(now_ms() + 3_600_000),
                    is_downloadable: false,
                }),
                rss_feed: Some(ItemRssFeed {
                    id: "fd-1".into(),
                    entity_id: "item-1".into(),
                    slug: "rss-one".into(),
                    feed_url: "http://127.0.0.1:21872/feed/rss-one".into(),
                    prevent_indexing: true,
                }),
                is_admin: true,
            });
            s.set_language(LanguageMode::German);
        });
        app.settle();
        app.key("share-public-url");
        app.key("share-copy-public");
        app.key("share-play-public");
        app.key("share-revoke-public");
        app.key("share-rss-url");
        app.key("share-copy-rss");
        app.key("share-play-rss");
        app.key("share-close-rss");
        app.assert_a11y_guidelines();

        let mut narrow_state = server_state(true).0;
        narrow_state.shares.info = app.state().shares.info.clone();
        narrow_state.shares.book_id = app.state().shares.book_id.clone();
        narrow_state.shares.active_source = app.state().shares.active_source.clone();
        narrow_state.shares.is_admin = true;
        narrow_state.active_dialog = Some(ActiveDialog::ShareBook(id.clone()));
        let mut narrow = TestApp::new((320.0, 640.0), narrow_state, spec().view).scale(1.0);
        narrow.settle();
        narrow.assert_a11y_guidelines();

        let mut desktop_state = server_state(true).0;
        desktop_state.shares.info = app.state().shares.info.clone();
        desktop_state.shares.book_id = app.state().shares.book_id.clone();
        desktop_state.shares.active_source = app.state().shares.active_source.clone();
        desktop_state.shares.is_admin = true;
        desktop_state.active_dialog = Some(ActiveDialog::ShareBook(id.clone()));
        let mut desktop = TestApp::new((1280.0, 800.0), desktop_state, spec().view).scale(1.0);
        desktop.settle();
        desktop.assert_a11y_guidelines();

        let (mut non_admin, non_id) = server_state(false);
        non_admin.network_status = hobel::connectivity::NetworkStatus {
            online: true,
            ..hobel::connectivity::NetworkStatus::unknown()
        };
        let mut app_ro = TestApp::phone(non_admin, spec().view);
        app_ro.runtime_mut().update(|s, tx| {
            s.open_share_dialog(&non_id, tx);
            s.shares.loading = false;
        });
        app_ro.settle();
        app_ro.key("share-public-no-admin");
        app_ro.key("share-rss-no-admin");
        assert!(app_ro.find_key("share-create-public").is_none());
        assert!(app_ro.find_key("share-open-rss").is_none());
        app_ro.assert_a11y_guidelines();

        app_ro.runtime_mut().update(|s, tx| {
            s.server_sessions.remove("srv-1");
            s.open_share_dialog(&non_id, tx);
        });
        app_ro.settle();
        app_ro.key("share-public-signin");

        app_ro.runtime_mut().update(|s, _| {
            s.close_share_dialog();
            s.select_tab(crate::model::AppTab::Settings);
        });
        app_ro.settle();
        app_ro.tap_key("settings-open-share-link");
        app_ro.settle();
        app_ro.key("open-share-link-dialog-dialog");
        app_ro.key("open-share-link-input");
        app_ro.key("open-share-link-play");
        app_ro.assert_a11y_guidelines();

        // Detail top-bar share icon opens the same Share & links dialog.
        let (mut detail_state, detail_id) = server_state(true);
        detail_state.theme_mode = crate::state::ThemeMode::Light;
        let mut detail_app = TestApp::phone(detail_state, spec().view);
        detail_app
            .runtime_mut()
            .update(|s, tx| s.open_book(detail_id, tx));
        detail_app.settle();
        detail_app.tap_key("detail-share");
        detail_app.settle();
        detail_app.key("share-book-dialog-dialog");
        detail_app.assert_a11y_guidelines();

        // Now Playing overflow share action closes player and opens Share & links dialog.
        let (np_state, np_id) = server_state(true);
        let np_book = np_state.book(&np_id).unwrap().clone();
        let mut np_app = TestApp::phone(np_state, spec().view);
        np_app.runtime_mut().update(|s, tx| {
            s.player.load_demo(np_book, tx.clock(), false);
            s.open_player();
            s.set_player_panel(crate::state::PlayerPanel::Overflow, tx);
        });
        np_app.settle();
        np_app.tap_key("ov-share");
        np_app.settle();
        np_app.key("share-book-dialog-dialog");
        np_app.assert_a11y_guidelines();

        if let Ok(snap_dir) = std::env::var("OPENAUDIBLE_SHARES_SNAP_DIR") {
            std::fs::create_dir_all(&snap_dir).unwrap();
            std::fs::write(
                format!("{snap_dir}/share-phone-de.png"),
                app.render_png_bytes().unwrap(),
            )
            .unwrap();
            std::fs::write(
                format!("{snap_dir}/share-desktop-de.png"),
                desktop.render_png_bytes().unwrap(),
            )
            .unwrap();
            std::fs::write(
                format!("{snap_dir}/share-phone-light.png"),
                detail_app.render_png_bytes().unwrap(),
            )
            .unwrap();
        }
    }

    #[test]
    fn persistence_expiry_isolation_and_disabled_sync_boundaries() {
        let dir = std::env::temp_dir().join(format!("oa-shares-test-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let prefs_path = dir.join("prefs.json");

        let (mut state, _) = server_state(true);
        state.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
        state.shares.cached.insert(
            "srv-1:item-1".into(),
            ItemShareInfo {
                media_item_id: Some("media-1".into()),
                public_share: Some(PublicShare {
                    id: "sh-1".into(),
                    media_item_id: "media-1".into(),
                    slug: "active-one".into(),
                    url: "http://127.0.0.1:21872/share/active-one".into(),
                    expires_at_ms: Some(now_ms() + 600_000),
                    is_downloadable: true,
                }),
                rss_feed: None,
                is_admin: true,
            },
        );
        state.shares.cached.insert(
            "srv-2:item-9".into(),
            ItemShareInfo {
                media_item_id: Some("media-9".into()),
                public_share: Some(PublicShare {
                    id: "sh-expired".into(),
                    media_item_id: "media-9".into(),
                    slug: "expired-one".into(),
                    url: "http://127.0.0.1:21872/share/expired-one".into(),
                    expires_at_ms: Some(now_ms().saturating_sub(1_000)),
                    is_downloadable: false,
                }),
                rss_feed: None,
                is_admin: true,
            },
        );
        state.on_close();

        let reopened = hobel::prefs::Prefs::at(&prefs_path);
        let saved: serde_json::Value = reopened.get("settings").expect("saved settings");
        assert!(saved["cached_shares"]["srv-1:item-1"].is_object());

        let mut app = TestApp::phone(state, spec().view);
        app.runtime_mut().update(|s, tx| {
            s.clear_source_shares("srv-1");
            s.set_progress_sync(false, tx);
            let mut public_book: Book = demo_books().remove(0);
            public_book.id = "public-rss:demo".into();
            public_book.source_id = "public-rss".into();
            public_book.source_kind = SourceKind::Server;
            public_book.remote_id = None;
            s.player.load_demo(public_book, tx.clock(), false);
            s.playback_changed(tx);
        });
        assert!(!app.state().shares.cached.contains_key("srv-1:item-1"));
        let mut srv2 = app.state().shares.cached["srv-2:item-9"].clone();
        srv2.prune_expired(now_ms());
        assert!(srv2.public_share.is_none());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = ShareExpiry::OneHour;
        let _ = By::key("share-book-dialog");
    }

    #[test]
    fn live_abs_private_vs_public_shares_expiry_revocation_rss_and_permissions() {
        let Ok(server) = std::env::var("OPENAUDIBLE_TEST_SERVER") else {
            return;
        };
        let Ok(user_a) = std::env::var("OPENAUDIBLE_TEST_USERNAME") else {
            return;
        };
        let Ok(pass_a) = std::env::var("OPENAUDIBLE_TEST_PASSWORD") else {
            return;
        };
        let Ok(root_user) = std::env::var("OA_QA_ROOT_USERNAME") else {
            return;
        };
        let Ok(root_pass) = std::env::var("OA_QA_ROOT_PASSWORD") else {
            return;
        };

        pollster::block_on(async {
            let root_acct = Client::new(&server)
                .unwrap()
                .login(&root_user, &root_pass)
                .await
                .unwrap();
            assert!(root_acct.session.is_admin);
            let root_client = Client::authorized(&root_acct.session).unwrap();

            let a_acct = Client::new(&server)
                .unwrap()
                .login(&user_a, &pass_a)
                .await
                .unwrap();
            assert!(!a_acct.session.is_admin);
            let a_client = Client::authorized(&a_acct.session).unwrap();

            if let (Ok(ro_user), Ok(ro_pass)) = (
                std::env::var("OA_QA_READONLY_USERNAME"),
                std::env::var("OA_QA_READONLY_PASSWORD"),
            ) {
                let ro_acct = Client::new(&server)
                    .unwrap()
                    .login(&ro_user, &ro_pass)
                    .await
                    .unwrap();
                assert!(!ro_acct.session.is_admin);
            }

            let libs = root_client.fetch_libraries().await.unwrap();
            let lib = libs.into_iter().find(|l| l.media_type == "book").unwrap();
            let items = root_client.fetch_library_items(&lib.id).await.unwrap();
            let item = items.into_iter().find(|b| !b.ebook_only).unwrap();
            let item_id = item.remote_id.clone().unwrap();

            // 1. Private link has no token and requires authentication to fetch item API.
            let private_url = a_client.private_item_url(&item_id);
            assert!(url_has_no_secret(&private_url));
            assert!(!private_url.contains(&a_acct.session.token));
            let unauth_item_url = Url::parse(&format!(
                "{}/api/items/{item_id}",
                server.trim_end_matches('/')
            ))
            .unwrap();
            let unauth_err = fetch_public_bytes(&unauth_item_url, None, 65_536)
                .await
                .unwrap_err();
            assert_eq!(unauth_err, status_error(401));

            // 2. Live role & share info check.
            let info = root_client.fetch_item_share_info(&item_id).await.unwrap();
            assert!(info.is_admin);
            let media_id = info.media_item_id.clone().unwrap();
            if let Some(old_share) = info.public_share {
                root_client
                    .revoke_public_share(&old_share.id)
                    .await
                    .unwrap();
            }
            if let Some(old_feed) = info.rss_feed {
                root_client.close_rss_feed(&old_feed.id).await.unwrap();
            }

            // 3. Non-admin permission boundary (403 -> admin_required).
            let denied_share = a_client
                .create_public_share(&media_id, "oa-denied-share", None, false)
                .await;
            assert_eq!(
                denied_share.unwrap_err(),
                Error::from(crate::t!("shares.admin_required").to_owned())
            );
            let denied_rss = a_client
                .open_rss_feed(&item_id, "oa-denied-rss", true)
                .await;
            assert_eq!(
                denied_rss.unwrap_err(),
                Error::from(crate::t!("shares.admin_required").to_owned())
            );

            // 4. Short-expiry public share: public access works with cookie, fails without cookie,
            //    and stops working once expired.
            let exp_slug = format!("oa-exp-{}", now_ms());
            let exp_ms = ShareExpiry::CustomMillis(1_500).expires_at_ms(now_ms());
            let exp_share = root_client
                .create_public_share(&media_id, &exp_slug, exp_ms, false)
                .await
                .unwrap();
            assert!(url_has_no_secret(&exp_share.url));
            let (base_url, parsed_slug) = parse_public_share_target(&exp_share.url).unwrap();
            let guest = fetch_public_share(&base_url, &parsed_slug).await.unwrap();
            assert!(!guest.tracks.is_empty());
            let cookie = guest.cookie.as_deref().expect("share_session_id cookie");
            let track_url = Url::parse(&guest.tracks[0].content_url).unwrap();
            let audio_bytes = fetch_public_bytes(&track_url, Some(cookie), 1024 * 1024)
                .await
                .unwrap();
            assert!(!audio_bytes.is_empty());
            let no_cookie_err = fetch_public_bytes(&track_url, None, 65_536)
                .await
                .unwrap_err();
            assert_eq!(no_cookie_err, status_error(404));
            if let Some(cov) = guest.cover_url.as_deref() {
                let cov_bytes =
                    fetch_public_bytes(&Url::parse(cov).unwrap(), Some(cookie), 1024 * 1024)
                        .await
                        .unwrap();
                assert!(!cov_bytes.is_empty());
            }

            std::thread::sleep(std::time::Duration::from_millis(1_800));
            let expired_err = fetch_public_share(&base_url, &parsed_slug)
                .await
                .unwrap_err();
            assert_eq!(
                expired_err,
                Error::from(crate::t!("shares.share_unavailable").to_owned())
            );

            // 5. Public share creation and explicit revocation.
            let rev_slug = format!("oa-rev-{}", now_ms());
            let created = root_client
                .create_public_share(
                    &media_id,
                    &rev_slug,
                    ShareExpiry::OneHour.expires_at_ms(now_ms()),
                    true,
                )
                .await
                .unwrap();
            let info_after = root_client.fetch_item_share_info(&item_id).await.unwrap();
            assert_eq!(
                info_after.public_share.as_ref().map(|s| &s.id),
                Some(&created.id)
            );
            root_client.revoke_public_share(&created.id).await.unwrap();
            let (base2, slug2) = parse_public_share_target(&created.url).unwrap();
            assert!(fetch_public_share(&base2, &slug2).await.is_err());

            // 6. RSS feed open, unauthenticated RSS XML + enclosure playback, non-admin read vs
            //    denied close, and admin close.
            let rss_slug = format!("oa-rss-{}", now_ms());
            let feed = root_client
                .open_rss_feed(&item_id, &rss_slug, true)
                .await
                .unwrap();
            assert!(url_has_no_secret(&feed.feed_url));
            assert!(!feed.feed_url.contains(&root_acct.session.token));
            let feed_url = parse_rss_target(&feed.feed_url).unwrap();
            let rss_play = fetch_rss_feed(&feed_url).await.unwrap();
            assert!(!rss_play.tracks.is_empty());
            let enc_bytes = fetch_public_bytes(
                &Url::parse(&rss_play.tracks[0].content_url).unwrap(),
                None,
                1024 * 1024,
            )
            .await
            .unwrap();
            assert!(!enc_bytes.is_empty());

            let a_info = a_client.fetch_item_share_info(&item_id).await.unwrap();
            assert!(!a_info.is_admin);
            assert_eq!(a_info.rss_feed.as_ref().map(|f| &f.id), Some(&feed.id));
            assert!(a_client.close_rss_feed(&feed.id).await.is_err());

            root_client.close_rss_feed(&feed.id).await.unwrap();
            assert_eq!(
                fetch_rss_feed(&feed_url).await.unwrap_err(),
                Error::from(crate::t!("shares.rss_unavailable").to_owned())
            );

            // 7. Revoked login boundary check.
            if let Ok(rev_tok) = std::env::var("OA_QA_REVOKED_TOKEN") {
                let rev_client = Client::authorized(&AuthSession {
                    refresh_token: None,
                    server: server.clone(),
                    username: "qa-revoked".into(),
                    token: rev_tok,
                    is_admin: false,
                })
                .unwrap();
                assert_eq!(
                    rev_client
                        .fetch_item_share_info(&item_id)
                        .await
                        .unwrap_err(),
                    status_error(401)
                );
            }
        });
    }
}
