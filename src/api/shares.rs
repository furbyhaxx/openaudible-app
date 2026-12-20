//! Private links, public item shares (creation, expiry, revocation, guest playback)
//! and unauthenticated RSS feeds.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use super::{AudioTrack, Client, Error, JSON_LIMIT, Result, status_error};
use crate::model::{Book, Chapter, now_ms};
use crate::sources::SourceKind;

const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;

/// Expiry preset for creating a public item share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareExpiry {
    OneHour,
    OneDay,
    SevenDays,
    Never,
    CustomMillis(u64),
}

impl ShareExpiry {
    /// Returns the Unix epoch expiration timestamp in milliseconds, or `None` for no expiry.
    pub fn expires_at_ms(self, now_ms: u64) -> Option<u64> {
        match self {
            Self::OneHour => Some(now_ms.saturating_add(HOUR_MS)),
            Self::OneDay => Some(now_ms.saturating_add(DAY_MS)),
            Self::SevenDays => Some(now_ms.saturating_add(7 * DAY_MS)),
            Self::Never => None,
            Self::CustomMillis(ms) => Some(now_ms.saturating_add(ms.max(1))),
        }
    }
}

/// Active public share metadata for a library item's media.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicShare {
    pub id: String,
    pub media_item_id: String,
    pub slug: String,
    pub url: String,
    pub expires_at_ms: Option<u64>,
    pub is_downloadable: bool,
}

impl PublicShare {
    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.expires_at_ms.is_some_and(|exp| exp <= now_ms)
    }
}

/// Active RSS feed metadata for a library item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRssFeed {
    pub id: String,
    pub entity_id: String,
    pub slug: String,
    pub feed_url: String,
    pub prevent_indexing: bool,
}

/// Live or cached sharing state for a server item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemShareInfo {
    pub media_item_id: Option<String>,
    pub public_share: Option<PublicShare>,
    pub rss_feed: Option<ItemRssFeed>,
    pub is_admin: bool,
}

impl ItemShareInfo {
    pub fn prune_expired(&mut self, now_ms: u64) {
        if self
            .public_share
            .as_ref()
            .is_some_and(|share| share.is_expired(now_ms))
        {
            self.public_share = None;
        }
    }
}

/// Unauthenticated public-share playback payload fetched from `/public/share/:slug`.
#[derive(Clone, Debug)]
pub struct PublicSharePlayback {
    pub share: PublicShare,
    pub book: Book,
    pub tracks: Vec<AudioTrack>,
    pub cover_url: Option<String>,
    pub cookie: Option<String>,
}

/// Unauthenticated RSS feed playback payload parsed from `/feed/:slug`.
#[derive(Clone, Debug)]
pub struct RssFeedPlayback {
    pub feed_url: String,
    pub book: Book,
    pub tracks: Vec<AudioTrack>,
    pub cover_url: Option<String>,
}

/// Ensures a link carries no credentials, query parameters, or fragments (and no token).
pub fn url_has_no_secret(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

/// Normalizes a user-entered slug into safe URL path characters.
pub fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | ' ') && !out.is_empty() && !prev_dash {
            out.push(if ch == '_' { '_' } else { '-' });
            prev_dash = true;
        }
    }
    while out.ends_with('-') || out.ends_with('_') {
        out.pop();
    }
    out
}

/// Parses an Audiobookshelf `/share/<slug>` or `/public/share/<slug>` URL into `(server_base, slug)`.
pub fn parse_public_share_target(raw: &str) -> Option<(Url, String)> {
    let url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let segments: Vec<&str> = url.path_segments()?.collect();
    let idx = segments.iter().rposition(|seg| *seg == "share")?;
    let slug = *segments.get(idx + 1)?;
    if slug.is_empty() {
        return None;
    }
    let prefix_end = if idx > 0 && segments[idx - 1] == "public" {
        idx - 1
    } else {
        idx
    };
    let mut base = url.clone();
    base.set_query(None);
    base.set_fragment(None);
    {
        let mut path = base.path_segments_mut().ok()?;
        path.clear();
        for seg in &segments[..prefix_end] {
            if !seg.is_empty() {
                path.push(seg);
            }
        }
        path.push("");
    }
    Some((base, slug.to_owned()))
}

/// Parses an Audiobookshelf RSS feed URL (`/feed/<slug>` or explicit HTTP(S) feed link).
pub fn parse_rss_target(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url)
}

/// Parses an ABS `expiresAt` field (epoch ms number or ISO-8601 UTC string) into epoch ms.
pub fn parse_abs_timestamp_ms(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        Value::Number(n) => n.as_u64().filter(|&ms| ms > 0),
        Value::String(s) => parse_rfc3339_utc_ms(s.trim()),
        _ => None,
    }
}

fn parse_rfc3339_utc_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z').or_else(|| s.strip_suffix("+00:00"))?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if d.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hms, frac) = match time.split_once('.') {
        Some((hms, frac)) => (hms, frac),
        None => (time, ""),
    };
    let mut t = hms.split(':');
    let hour: u64 = t.next()?.parse().ok()?;
    let minute: u64 = t.next()?.parse().ok()?;
    let second: u64 = t.next()?.parse().ok()?;
    if t.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis: u64 = if frac.is_empty() {
        0
    } else {
        let mut padded = frac.chars().take(3).collect::<String>();
        while padded.len() < 3 {
            padded.push('0');
        }
        padded.parse().ok()?
    };
    let days = days_from_civil(year, month, day)?;
    let secs = (days as u64)
        .checked_mul(86_400)?
        .checked_add(hour * 3_600 + minute * 60 + second)?;
    secs.checked_mul(1_000)?.checked_add(millis)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u32;
    let m = month;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + i64::from(doe) - 719_468;
    (days >= 0).then_some(days)
}

fn join_base(base: &Url, path: &str) -> Option<Url> {
    let trimmed = path.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let parsed = Url::parse(trimmed).ok()?;
        return (parsed.origin() == base.origin()
            && parsed.username().is_empty()
            && parsed.password().is_none())
        .then_some(parsed);
    }
    let rel = if let Some(idx) = trimmed.find("/public/") {
        &trimmed[idx + 1..]
    } else if let Some(idx) = trimmed.find("/feed/") {
        &trimmed[idx + 1..]
    } else {
        trimmed.strip_prefix('/').unwrap_or(trimmed)
    };
    base.join(rel).ok()
}

fn share_slug_url(base: &Url, slug: &str) -> String {
    let mut url = base.clone();
    if let Ok(mut segs) = url.path_segments_mut() {
        segs.pop_if_empty().extend(["share", slug]);
    }
    url.into()
}

fn slug_from_feed_url(feed_url: &str) -> String {
    Url::parse(feed_url)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut s| s.next_back().map(str::to_owned))
        })
        .unwrap_or_default()
}

fn map_share_status_error(status: u16, conflict_msg: Option<&str>) -> Error {
    match status {
        401 => status_error(401),
        403 => Error::Message(crate::t!("shares.admin_required").into()),
        404 => status_error(404),
        409 => Error::Message(
            conflict_msg
                .unwrap_or_else(|| crate::t!("shares.slug_or_item_exists"))
                .into(),
        ),
        400 => Error::Message(crate::t!("shares.invalid_request").into()),
        _ => status_error(status),
    }
}

impl Client {
    /// Fetches live role (`is_admin`), `media.id`, active public share, and active RSS feed for `item_id`.
    pub(crate) async fn fetch_item_share_info(&self, item_id: &str) -> Result<ItemShareInfo> {
        #[derive(Deserialize)]
        struct Me {
            #[serde(rename = "type", default)]
            user_type: String,
        }
        let me_resp = self
            .raw_request("GET", self.url(&["api", "me"]), None, JSON_LIMIT)
            .await?;
        if !(200..300).contains(&me_resp.status) {
            return Err(status_error(me_resp.status));
        }
        let me: Me = serde_json::from_slice(&me_resp.bytes).map_err(|_| Error::InvalidResponse)?;
        let is_admin = matches!(me.user_type.as_str(), "root" | "admin");

        let mut url = self.url(&["api", "items", item_id]);
        url.query_pairs_mut()
            .append_pair("expanded", "1")
            .append_pair("include", "rssfeed,share");
        let item_resp = self.raw_request("GET", url, None, JSON_LIMIT).await?;
        if !(200..300).contains(&item_resp.status) {
            return Err(status_error(item_resp.status));
        }
        let raw: ItemShareEnvelope =
            serde_json::from_slice(&item_resp.bytes).map_err(|_| Error::InvalidResponse)?;
        let mut info = ItemShareInfo {
            media_item_id: raw.media.id,
            public_share: raw
                .media_item_share
                .map(|share| share.into_public(&self.base)),
            rss_feed: raw.rss_feed.map(|feed| feed.into_item_feed(&self.base)),
            is_admin,
        };
        info.prune_expired(now_ms());
        Ok(info)
    }

    /// Creates a public share on ABS (`POST /api/share/mediaitem`). Requires admin permission.
    pub(crate) async fn create_public_share(
        &self,
        media_item_id: &str,
        slug: &str,
        expires_at_ms: Option<u64>,
        is_downloadable: bool,
    ) -> Result<PublicShare> {
        let clean = sanitize_slug(slug);
        if clean.is_empty() {
            return Err(Error::Message(crate::t!("shares.invalid_slug").into()));
        }
        let body = json!({
            "slug": clean,
            "expiresAt": expires_at_ms.unwrap_or(0),
            "mediaItemType": "book",
            "mediaItemId": media_item_id,
            "isDownloadable": is_downloadable,
        });
        let resp = self
            .raw_request(
                "POST",
                self.url(&["api", "share", "mediaitem"]),
                Some(body),
                JSON_LIMIT,
            )
            .await?;
        if !(200..300).contains(&resp.status) {
            let msg = std::str::from_utf8(&resp.bytes).ok().map(str::trim);
            return Err(map_share_status_error(resp.status, msg));
        }
        let raw: RawShare =
            serde_json::from_slice(&resp.bytes).map_err(|_| Error::InvalidResponse)?;
        Ok(raw.into_public(&self.base))
    }

    /// Revokes an existing public share (`DELETE /api/share/mediaitem/:id`). Requires admin permission.
    pub(crate) async fn revoke_public_share(&self, share_id: &str) -> Result<()> {
        let resp = self
            .raw_request(
                "DELETE",
                self.url(&["api", "share", "mediaitem", share_id]),
                None,
                JSON_LIMIT,
            )
            .await?;
        if !(200..300).contains(&resp.status) {
            return Err(map_share_status_error(resp.status, None));
        }
        Ok(())
    }

    /// Opens an unauthenticated RSS feed for a book (`POST /api/feeds/item/:id/open`). Admin only.
    pub(crate) async fn open_rss_feed(
        &self,
        item_id: &str,
        slug: &str,
        prevent_indexing: bool,
    ) -> Result<ItemRssFeed> {
        let clean = sanitize_slug(slug);
        if clean.is_empty() {
            return Err(Error::Message(crate::t!("shares.invalid_slug").into()));
        }
        let server_address = self.base.as_str().trim_end_matches('/');
        let body = json!({
            "serverAddress": server_address,
            "slug": clean,
            "metadataDetails": {
                "preventIndexing": prevent_indexing,
            },
        });
        let resp = self
            .raw_request(
                "POST",
                self.url(&["api", "feeds", "item", item_id, "open"]),
                Some(body),
                JSON_LIMIT,
            )
            .await?;
        if !(200..300).contains(&resp.status) {
            let msg = std::str::from_utf8(&resp.bytes).ok().map(str::trim);
            return Err(map_share_status_error(resp.status, msg));
        }
        #[derive(Deserialize)]
        struct Envelope {
            feed: RawFeed,
        }
        let parsed: Envelope =
            serde_json::from_slice(&resp.bytes).map_err(|_| Error::InvalidResponse)?;
        Ok(parsed.feed.into_item_feed(&self.base))
    }

    /// Closes an active RSS feed (`POST /api/feeds/:id/close`). Requires admin permission.
    pub(crate) async fn close_rss_feed(&self, feed_id: &str) -> Result<()> {
        let resp = self
            .raw_request(
                "POST",
                self.url(&["api", "feeds", feed_id, "close"]),
                None,
                JSON_LIMIT,
            )
            .await?;
        if !(200..300).contains(&resp.status) {
            return Err(map_share_status_error(resp.status, None));
        }
        Ok(())
    }
}

/// Fetches a public share without any account token (`GET /public/share/:slug`).
pub(crate) async fn fetch_public_share(
    server_base: &Url,
    slug: &str,
) -> Result<PublicSharePlayback> {
    let mut url = server_base.clone();
    {
        let mut segs = url
            .path_segments_mut()
            .map_err(|_| Error::Message("Invalid public share URL.".into()))?;
        segs.pop_if_empty().extend(["public", "share", slug]);
    }
    let resp = Client::public_request("GET", url, None, None, JSON_LIMIT).await?;
    if resp.status == 404 {
        return Err(Error::Message(crate::t!("shares.share_unavailable").into()));
    }
    if !(200..300).contains(&resp.status) {
        return Err(status_error(resp.status));
    }
    let raw: RawPublicShareResponse =
        serde_json::from_slice(&resp.bytes).map_err(|_| Error::InvalidResponse)?;
    let share = PublicShare {
        id: raw.id,
        media_item_id: raw.media_item_id,
        slug: raw.slug.clone(),
        url: share_slug_url(server_base, &raw.slug),
        expires_at_ms: raw.expires_at.as_ref().and_then(parse_abs_timestamp_ms),
        is_downloadable: raw.is_downloadable,
    };
    if share.is_expired(now_ms()) {
        return Err(Error::Message(crate::t!("shares.share_unavailable").into()));
    }
    let session = raw
        .playback_session
        .ok_or_else(|| Error::Message(crate::t!("shares.share_unavailable").into()))?;
    let mut tracks = Vec::with_capacity(session.audio_tracks.len());
    for tr in session.audio_tracks {
        let track_url = join_base(server_base, &tr.content_url)
            .filter(|u| url_has_no_secret(u.as_str()))
            .ok_or_else(|| {
                Error::Message("Audiobookshelf returned an invalid public stream URL.".into())
            })?;
        tracks.push(AudioTrack {
            index: Default::default(),
            content_url: track_url.into(),
            duration: tr.duration,
            start_offset: tr.start_offset,
            mime_type: tr.mime_type,
        });
    }
    if tracks.is_empty() {
        return Err(Error::Message(crate::t!("shares.no_audio").into()));
    }
    tracks.sort_by(|a, b| a.start_offset.total_cmp(&b.start_offset));
    let total_duration = tracks.last().map_or(session.duration, |t| {
        (t.start_offset + t.duration).max(session.duration)
    });
    let cover_url = session
        .cover_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .and_then(|_| {
            let mut cov = server_base.clone();
            cov.path_segments_mut()
                .ok()?
                .pop_if_empty()
                .extend(["public", "share", &raw.slug, "cover"]);
            Some(cov.into())
        });
    let mut chapters = session.chapters;
    super::normalize_chapters(&mut chapters);
    let book = Book {
        ebook_file: Default::default(),
        ebook_format: Default::default(),
        ebook_location: Default::default(),
        ebook_progress: 0.0,
        last_read_at: 0,
        authors: Default::default(),
        narrators: Default::default(),
        series_entries: Default::default(),
        id: format!("public-share:{}", raw.slug),
        source_id: "public-share".into(),
        source_name: crate::t!("shares.public_source_label").into(),
        source_kind: SourceKind::Server,
        remote_id: None,
        episode_id: None,
        title: session
            .display_title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| raw.slug.clone()),
        author: session.display_author.unwrap_or_default(),
        narrator: String::new(),
        description: String::new(),
        series: String::new(),
        genres: Vec::new(),
        year: String::new(),
        language: String::new(),
        ebook_only: false,
        duration: total_duration.max(0.0),
        has_cover: cover_url.is_some(),
        chapter_count: chapters.len(),
        chapters,
        position: session.current_time.clamp(0.0, total_duration.max(0.0)),
        finished: false,
        added_at: 0,
        last_listened_at: 0,
    };
    Ok(PublicSharePlayback {
        share,
        book,
        tracks,
        cover_url,
        cookie: resp.share_cookie,
    })
}

/// Fetches and parses an unauthenticated RSS feed (`GET /feed/:slug`).
pub(crate) async fn fetch_rss_feed(feed_url: &Url) -> Result<RssFeedPlayback> {
    let resp = Client::public_request("GET", feed_url.clone(), None, None, JSON_LIMIT).await?;
    if resp.status == 404 {
        return Err(Error::Message(crate::t!("shares.rss_unavailable").into()));
    }
    if !(200..300).contains(&resp.status) {
        return Err(status_error(resp.status));
    }
    let xml = std::str::from_utf8(&resp.bytes)
        .map_err(|_| Error::Message(crate::t!("shares.rss_invalid").into()))?;
    parse_rss_feed_xml(xml, feed_url.as_str())
}

/// Fetches public bytes (such as cover art) without any account Authorization header.
pub(crate) async fn fetch_public_bytes(
    url: &Url,
    cookie: Option<&str>,
    limit: usize,
) -> Result<Vec<u8>> {
    let resp = Client::public_request("GET", url.clone(), cookie, None, limit).await?;
    if !(200..300).contains(&resp.status) {
        return Err(status_error(resp.status));
    }
    Ok(resp.bytes)
}

/// Parses an RSS 2.0 XML feed into playable audio tracks and book metadata without auth.
pub fn parse_rss_feed_xml(xml: &str, feed_url: &str) -> Result<RssFeedPlayback> {
    let channel = extract_tag_inner(xml, "channel")
        .ok_or_else(|| Error::Message(crate::t!("shares.rss_invalid").into()))?;
    let first_item_idx = channel.find("<item").unwrap_or(channel.len());
    let channel_head = &channel[..first_item_idx];

    let title = extract_tag_text(channel_head, "title")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "RSS Audiobook".into());
    let author = extract_tag_text(channel_head, "itunes:author")
        .or_else(|| extract_tag_text(channel_head, "author"))
        .unwrap_or_default();
    let description = extract_tag_text(channel_head, "description")
        .or_else(|| extract_tag_text(channel_head, "itunes:summary"))
        .map(super::plain_description)
        .unwrap_or_default();
    let cover_url = extract_attr(channel_head, "itunes:image", "href")
        .or_else(|| {
            extract_tag_inner(channel_head, "image").and_then(|img| extract_tag_text(img, "url"))
        })
        .filter(|u| {
            Url::parse(u).ok().is_some_and(|parsed| {
                matches!(parsed.scheme(), "http" | "https")
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
            })
        });

    let mut tracks = Vec::new();
    let mut chapters = Vec::new();
    let mut start_offset = 0.0;
    let mut search_from = 0;
    let mut idx = 0u32;
    while let Some(rel_start) = channel[search_from..].find("<item") {
        let start = search_from + rel_start;
        let after_open = match channel[start..].find('>') {
            Some(pos) => start + pos + 1,
            None => break,
        };
        let end = match channel[after_open..].find("</item>") {
            Some(pos) => after_open + pos,
            None => break,
        };
        let item_body = &channel[after_open..end];
        search_from = end + "</item>".len();

        let Some(enclosure_url) = extract_attr(item_body, "enclosure", "url") else {
            continue;
        };
        let Ok(parsed_url) = Url::parse(&enclosure_url) else {
            continue;
        };
        if !matches!(parsed_url.scheme(), "http" | "https")
            || !parsed_url.username().is_empty()
            || parsed_url.password().is_some()
        {
            continue;
        }
        let mime_type = extract_attr(item_body, "enclosure", "type").unwrap_or_default();
        let duration = extract_tag_text(item_body, "itunes:duration")
            .and_then(|d| parse_rss_duration(&d))
            .unwrap_or(0.0)
            .max(0.0);
        let item_title = extract_tag_text(item_body, "title")
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("Track {}", idx + 1));

        tracks.push(AudioTrack {
            index: Default::default(),
            content_url: parsed_url.into(),
            duration,
            start_offset,
            mime_type,
        });
        if duration > 0.0 {
            chapters.push(Chapter {
                id: idx,
                start: start_offset,
                end: start_offset + duration,
                title: item_title,
            });
        }
        start_offset += duration;
        idx += 1;
    }
    if tracks.is_empty() {
        return Err(Error::Message(crate::t!("shares.no_audio").into()));
    }
    if chapters.len() == 1 {
        chapters.clear();
    }
    let slug = slug_from_feed_url(feed_url);
    let book = Book {
        ebook_file: Default::default(),
        ebook_format: Default::default(),
        ebook_location: Default::default(),
        ebook_progress: 0.0,
        last_read_at: 0,
        authors: Default::default(),
        narrators: Default::default(),
        series_entries: Default::default(),
        id: format!(
            "public-rss:{}",
            if slug.is_empty() { feed_url } else { &slug }
        ),
        source_id: "public-rss".into(),
        source_name: crate::t!("shares.rss_source_label").into(),
        source_kind: SourceKind::Server,
        remote_id: None,
        episode_id: None,
        title,
        author,
        narrator: String::new(),
        description,
        series: String::new(),
        genres: Vec::new(),
        year: String::new(),
        language: String::new(),
        ebook_only: false,
        duration: start_offset,
        has_cover: cover_url.is_some(),
        chapter_count: chapters.len(),
        chapters,
        position: 0.0,
        finished: false,
        added_at: 0,
        last_listened_at: 0,
    };
    Ok(RssFeedPlayback {
        feed_url: feed_url.to_owned(),
        book,
        tracks,
        cover_url,
    })
}

fn parse_rss_duration(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains(':') {
        return trimmed
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0);
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [m, s] => {
            let mins: f64 = m.trim().parse().ok()?;
            let secs: f64 = s.trim().parse().ok()?;
            Some(mins * 60.0 + secs)
        }
        [h, m, s] => {
            let hrs: f64 = h.trim().parse().ok()?;
            let mins: f64 = m.trim().parse().ok()?;
            let secs: f64 = s.trim().parse().ok()?;
            Some(hrs * 3600.0 + mins * 60.0 + secs)
        }
        _ => None,
    }
}

fn extract_tag_inner<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let start = pos + rel;
        let after_name = start + open.len();
        let next_ch = xml[after_name..].chars().next();
        if matches!(next_ch, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            let gt = after_name + xml[after_name..].find('>')?;
            if xml[..gt].ends_with('/') {
                return None;
            }
            let body_start = gt + 1;
            let body_end = body_start + xml[body_start..].find(&close)?;
            return Some(&xml[body_start..body_end]);
        }
        pos = after_name;
    }
    None
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let raw = extract_tag_inner(xml, tag)?.trim();
    let stripped = if let Some(inner) = raw
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
    {
        inner.to_owned()
    } else {
        decode_xml_entities(raw)
    };
    Some(stripped.trim().to_owned())
}

fn extract_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let start = pos + rel;
        let after_name = start + open.len();
        let next_ch = xml[after_name..].chars().next();
        if !matches!(next_ch, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            pos = after_name;
            continue;
        }
        let end = after_name + xml[after_name..].find('>')?;
        let attrs = &xml[after_name..end];
        for quote in ['"', '\''] {
            let needle = format!("{attr}={quote}");
            if let Some(a_idx) = attrs.find(&needle) {
                let val_start = a_idx + needle.len();
                if let Some(val_end) = attrs[val_start..].find(quote) {
                    return Some(decode_xml_entities(&attrs[val_start..val_start + val_end]));
                }
            }
        }
        return None;
    }
    None
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") => u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32),
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemShareEnvelope {
    media: EnvelopeMedia,
    #[serde(default)]
    media_item_share: Option<RawShare>,
    #[serde(default)]
    rss_feed: Option<RawFeed>,
}

#[derive(Deserialize)]
struct EnvelopeMedia {
    #[serde(default)]
    id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawShare {
    id: String,
    media_item_id: String,
    slug: String,
    #[serde(default)]
    expires_at: Option<Value>,
    #[serde(default)]
    is_downloadable: bool,
}

impl RawShare {
    fn into_public(self, base: &Url) -> PublicShare {
        let url = share_slug_url(base, &self.slug);
        PublicShare {
            id: self.id,
            media_item_id: self.media_item_id,
            slug: self.slug,
            url,
            expires_at_ms: self.expires_at.as_ref().and_then(parse_abs_timestamp_ms),
            is_downloadable: self.is_downloadable,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFeed {
    id: String,
    entity_id: String,
    feed_url: String,
    #[serde(default)]
    meta: RawFeedMeta,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFeedMeta {
    #[serde(default)]
    prevent_indexing: bool,
}

impl RawFeed {
    fn into_item_feed(self, base: &Url) -> ItemRssFeed {
        let abs = join_base(base, &self.feed_url)
            .map(String::from)
            .unwrap_or_else(|| self.feed_url.clone());
        let slug = slug_from_feed_url(&abs);
        ItemRssFeed {
            id: self.id,
            entity_id: self.entity_id,
            slug,
            feed_url: abs,
            prevent_indexing: self.meta.prevent_indexing,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPublicShareResponse {
    id: String,
    media_item_id: String,
    slug: String,
    #[serde(default)]
    expires_at: Option<Value>,
    #[serde(default)]
    is_downloadable: bool,
    #[serde(default)]
    playback_session: Option<RawPublicSession>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPublicSession {
    #[serde(default)]
    display_title: Option<String>,
    #[serde(default)]
    display_author: Option<String>,
    #[serde(default)]
    cover_path: Option<String>,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    current_time: f64,
    #[serde(default)]
    chapters: Vec<Chapter>,
    #[serde(default)]
    audio_tracks: Vec<AudioTrack>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AuthSession;
    #[test]
    fn private_and_public_links_reject_embedded_tokens_or_queries() {
        let mut session = AuthSession {
            refresh_token: None,
            server: "http://127.0.0.1:21872".into(),
            username: "qa-a".into(),
            token: "secret-jwt-token".into(),
            is_admin: false,
        };
        let client = Client::authorized(&session).unwrap();
        let priv_url = client.private_item_url("item-42");
        assert_eq!(priv_url, "http://127.0.0.1:21872/item/item-42");
        assert!(url_has_no_secret(&priv_url));
        assert!(!priv_url.contains("secret-jwt-token"));

        session.is_admin = true;
        assert!(!url_has_no_secret(
            "http://127.0.0.1:21872/item/1?token=abc"
        ));
        assert!(!url_has_no_secret(
            "http://user:pass@127.0.0.1:21872/share/x"
        ));
        assert!(url_has_no_secret("http://127.0.0.1:21872/share/my-slug"));
        assert!(url_has_no_secret("http://127.0.0.1:21872/feed/my-rss"));
    }

    #[test]
    fn parses_abs_iso_timestamp_and_checks_expiry() {
        let ts = parse_abs_timestamp_ms(&Value::String("2026-12-20T17:22:33.697Z".into()))
            .expect("iso timestamp");
        assert_eq!(ts, 1_797_787_353_697);
        let share = PublicShare {
            id: "s1".into(),
            media_item_id: "m1".into(),
            slug: "demo".into(),
            url: "http://127.0.0.1:21872/share/demo".into(),
            expires_at_ms: Some(ts),
            is_downloadable: false,
        };
        assert!(!share.is_expired(ts - 1));
        assert!(share.is_expired(ts));
        assert!(share.is_expired(ts + 1000));
    }

    #[test]
    fn parses_rss_feed_xml_enclosures_and_metadata_without_auth() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtd/podcast-1.0.dtd">
<channel>
  <title><![CDATA[Kids Story & One]]></title>
  <description><![CDATA[<p>A test book</p>]]></description>
  <itunes:author>QA Kids Author</itunes:author>
  <itunes:image href="http://127.0.0.1:21872/feed/kids-rss/cover.jpg"/>
  <item>
    <title><![CDATA[Part 1]]></title>
    <enclosure url="http://127.0.0.1:21872/feed/kids-rss/item/ep1/01.m4b" length="1234" type="audio/mp4"/>
    <itunes:duration>12</itunes:duration>
  </item>
  <item>
    <title>Part 2</title>
    <enclosure url="http://127.0.0.1:21872/feed/kids-rss/item/ep2/02.m4b" length="5678" type="audio/mp4"/>
    <itunes:duration>01:05</itunes:duration>
  </item>
</channel></rss>"#;
        let parsed = parse_rss_feed_xml(xml, "http://127.0.0.1:21872/feed/kids-rss").unwrap();
        assert_eq!(parsed.book.title, "Kids Story & One");
        assert_eq!(parsed.book.author, "QA Kids Author");
        assert_eq!(parsed.tracks.len(), 2);
        assert_eq!(parsed.tracks[0].start_offset, 0.0);
        assert_eq!(parsed.tracks[0].duration, 12.0);
        assert_eq!(parsed.tracks[1].start_offset, 12.0);
        assert_eq!(parsed.tracks[1].duration, 65.0);
        assert_eq!(parsed.book.duration, 77.0);
        assert_eq!(parsed.book.chapters.len(), 2);
        assert_eq!(
            parsed.cover_url.as_deref(),
            Some("http://127.0.0.1:21872/feed/kids-rss/cover.jpg")
        );
    }

    #[test]
    fn parses_public_share_and_rss_targets_from_urls() {
        let (base, slug) =
            parse_public_share_target("http://127.0.0.1:21872/share/book-one").unwrap();
        assert_eq!(base.as_str(), "http://127.0.0.1:21872/");
        assert_eq!(slug, "book-one");

        let (base2, slug2) =
            parse_public_share_target("https://abs.example/sub/public/share/book-two").unwrap();
        assert_eq!(base2.as_str(), "https://abs.example/sub/");
        assert_eq!(slug2, "book-two");

        assert!(parse_public_share_target("http://user:pw@127.0.0.1/share/x").is_none());
        assert!(parse_rss_target("http://127.0.0.1:21872/feed/my-feed").is_some());
        assert!(parse_rss_target("http://user:pw@127.0.0.1:21872/feed/my-feed").is_none());
    }
}
