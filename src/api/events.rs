//! Authenticated Audiobookshelf live event stream (Engine.IO v4 / Socket.IO v4).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;
use url::Url;

use super::{Client, Error, Item, JSON_LIMIT, Result, transport};
use crate::model::Book;

const TEXT_PLAIN: &str = "text/plain;charset=UTF-8";
const DEFAULT_POLL_TIMEOUT_MS: u32 = 55_000;

/// An audiobook item delivered by `item_added`, `items_added`, `item_updated`, or `items_updated`.
#[derive(Clone, Debug)]
pub struct EventItem {
    pub library_id: Option<String>,
    pub media_type: Option<String>,
    pub is_missing: bool,
    pub is_invalid: bool,
    pub book: Book,
    pub progress: Option<RemoteProgress>,
}

/// An item removed on the server (`item_removed` or `items_removed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedItem {
    pub id: String,
    pub library_id: Option<String>,
}

/// A remote listening progress update from `user_item_progress_updated` or `user_updated`.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteProgress {
    pub library_item_id: String,
    pub current_time: f64,
    pub duration: f64,
    pub is_finished: bool,
    pub last_update: u64,
    pub device_name: Option<String>,
}

/// A parsed Audiobookshelf server event.
#[derive(Clone, Debug)]
pub enum ServerEvent {
    ItemsAdded(Vec<EventItem>),
    ItemsUpdated(Vec<EventItem>),
    ItemsRemoved(Vec<RemovedItem>),
    ProgressUpdated(Vec<RemoteProgress>),
    SessionClosed(String),
    LibraryScanFinished { library_id: String },
}

/// Lifecycle and event notifications emitted by an [`EventSubscription`].
#[derive(Clone, Debug)]
pub enum EventNotice {
    Connected,
    Events(Vec<ServerEvent>),
    AuthFailed(String),
    Disconnected,
}

#[derive(Debug)]
pub(crate) enum EnginePacket {
    Open {
        sid: String,
        ping_interval_ms: u64,
        ping_timeout_ms: u64,
    },
    Close,
    Ping,
    Noop,
    SocketConnect,
    SocketDisconnect,
    SocketError(String),
    SocketInit,
    SocketAuthFailed(String),
    SocketEvent(ServerEvent),
    Ignore,
}

struct EventControl {
    base: Url,
    closed: AtomicBool,
    sid: Mutex<Option<String>>,
    #[cfg(target_arch = "wasm32")]
    abort: std::cell::RefCell<Option<web_sys::AbortController>>,
}

impl EventControl {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(controller) = self.abort.borrow_mut().take() {
            controller.abort();
        }
        let sid = self
            .sid
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sid) = sid {
            let url = socket_url(&self.base, Some(&sid));
            spawn_bg("event-close", async move {
                let _ = post_packet(&url, "1").await;
            });
        }
    }
}

/// Active subscription handle. Dropping or closing it unsubscribes immediately.
pub struct EventSubscription {
    control: Arc<EventControl>,
}

impl EventSubscription {
    pub fn close(&self) {
        self.control.close();
    }
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        self.control.close();
    }
}

impl Client {
    /// Subscribes to live Audiobookshelf events for this authenticated account.
    /// Returns `None` if no token is present or the background task cannot start.
    pub(crate) fn subscribe_events(
        &self,
        mut emit: impl FnMut(EventNotice) + Send + 'static,
    ) -> Option<EventSubscription> {
        let token = self.token.clone()?;
        let control = Arc::new(EventControl {
            base: self.base.clone(),
            closed: AtomicBool::new(false),
            sid: Mutex::new(None),
            #[cfg(target_arch = "wasm32")]
            abort: std::cell::RefCell::new(None),
        });
        let runner = Arc::clone(&control);
        let started = spawn_bg("events", async move {
            run_event_loop(runner, token, &mut emit).await;
        });
        if !started {
            return None;
        }
        Some(EventSubscription { control })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_bg(name: &str, job: impl Future<Output = ()> + Send + 'static) -> bool {
    hobel::task::spawn(format!("openaudible-{name}"), move || {
        pollster::block_on(job)
    })
    .is_ok()
}

#[cfg(target_arch = "wasm32")]
fn spawn_bg(_name: &str, job: impl Future<Output = ()> + 'static) -> bool {
    wasm_bindgen_futures::spawn_local(job);
    true
}

fn socket_url(base: &Url, sid: Option<&str>) -> Url {
    let mut url = base.clone();
    url.path_segments_mut()
        .expect("HTTP URL")
        .pop_if_empty()
        .extend(["socket.io", ""]);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("EIO", "4")
            .append_pair("transport", "polling");
        if let Some(sid) = sid {
            q.append_pair("sid", sid);
        }
    }
    url
}

async fn post_packet(url: &Url, payload: &str) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        transport::poll_request(
            "POST",
            url.clone(),
            Some(payload.to_owned()),
            Some(TEXT_PLAIN),
            JSON_LIMIT,
            false,
        )
        .await?;
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let signal = web_sys::AbortSignal::timeout_with_u32(12_000);
        transport::poll_request(
            "POST",
            url.clone(),
            Some(payload.to_owned()),
            Some(TEXT_PLAIN),
            JSON_LIMIT,
            Some(&signal),
        )
        .await?;
        Ok(())
    }
}

async fn poll_get(
    #[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))] control: &EventControl,
    url: &Url,
    timeout_ms: u32,
) -> Result<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = timeout_ms;
        let bytes =
            transport::poll_request("GET", url.clone(), None, None, JSON_LIMIT, true).await?;
        String::from_utf8(bytes)
            .map_err(|_| Error("Could not read the Audiobookshelf response.".into()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;

        struct PollGuard<'a> {
            control: &'a EventControl,
            window: Option<web_sys::Window>,
            timer_id: Option<i32>,
            _closure: Option<Closure<dyn FnMut()>>,
        }
        impl Drop for PollGuard<'_> {
            fn drop(&mut self) {
                if let (Some(win), Some(id)) = (&self.window, self.timer_id.take()) {
                    win.clear_timeout_with_handle(id);
                }
                *self.control.abort.borrow_mut() = None;
            }
        }

        if control.is_closed() {
            return Err(Error("Event subscription closed.".into()));
        }
        let controller = web_sys::AbortController::new()
            .map_err(|_| Error("Could not start Audiobookshelf events.".into()))?;
        let signal = controller.signal();
        let abort_ref = controller.clone();
        *control.abort.borrow_mut() = Some(controller);
        let window = web_sys::window();
        let mut timer_id = None;
        let mut guard_closure = None;
        if let Some(win) = &window {
            let cb = Closure::once(move || abort_ref.abort());
            if let Ok(id) = win.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                timeout_ms as i32,
            ) {
                timer_id = Some(id);
                guard_closure = Some(cb);
            }
        }
        let _guard = PollGuard {
            control,
            window,
            timer_id,
            _closure: guard_closure,
        };
        let bytes =
            transport::poll_request("GET", url.clone(), None, None, JSON_LIMIT, Some(&signal))
                .await?;
        String::from_utf8(bytes)
            .map_err(|_| Error("Could not read the Audiobookshelf response.".into()))
    }
}

async fn run_event_loop(
    control: Arc<EventControl>,
    token: String,
    emit: &mut (impl FnMut(EventNotice) + Send + 'static),
) {
    if control.is_closed() {
        return;
    }
    let open_url = socket_url(&control.base, None);
    let Ok(handshake_raw) = poll_get(&control, &open_url, 15_000).await else {
        if !control.is_closed() {
            emit(EventNotice::Disconnected);
        }
        return;
    };
    if control.is_closed() {
        return;
    }
    let packets = parse_polling_payload(&handshake_raw);
    let Some((sid, ping_interval_ms, ping_timeout_ms)) =
        packets.into_iter().find_map(|p| match p {
            EnginePacket::Open {
                sid,
                ping_interval_ms,
                ping_timeout_ms,
            } => Some((sid, ping_interval_ms, ping_timeout_ms)),
            _ => None,
        })
    else {
        if !control.is_closed() {
            emit(EventNotice::Disconnected);
        }
        return;
    };

    {
        let mut slot = control
            .sid
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if control.is_closed() {
            drop(slot);
            let close_url = socket_url(&control.base, Some(&sid));
            let _ = post_packet(&close_url, "1").await;
            return;
        }
        *slot = Some(sid.clone());
    }

    let sid_url = socket_url(&control.base, Some(&sid));
    if post_packet(&sid_url, "40").await.is_err() {
        if !control.is_closed() {
            emit(EventNotice::Disconnected);
        }
        return;
    }

    let timeout_ms = ping_interval_ms
        .saturating_add(ping_timeout_ms)
        .saturating_add(5_000)
        .clamp(15_000, DEFAULT_POLL_TIMEOUT_MS as u64) as u32;
    let mut auth_sent = false;
    let mut authed = false;

    while !control.is_closed() {
        let raw = match poll_get(&control, &sid_url, timeout_ms).await {
            Ok(raw) => raw,
            Err(_) => break,
        };
        if control.is_closed() {
            return;
        }
        let packets = parse_polling_payload(&raw);
        if packets.is_empty() {
            break;
        }
        let mut batch = Vec::new();
        for packet in packets {
            match packet {
                EnginePacket::Ping => {
                    if post_packet(&sid_url, "3").await.is_err() {
                        if !control.is_closed() {
                            emit(EventNotice::Disconnected);
                        }
                        return;
                    }
                }
                EnginePacket::Close | EnginePacket::Noop | EnginePacket::SocketDisconnect => {
                    if !control.is_closed() {
                        emit(EventNotice::Disconnected);
                    }
                    return;
                }
                EnginePacket::SocketError(msg) => {
                    let _ = msg;
                    if !control.is_closed() {
                        emit(EventNotice::Disconnected);
                    }
                    return;
                }
                EnginePacket::SocketConnect => {
                    if !auth_sent {
                        let Ok(token_json) = serde_json::to_string(&token) else {
                            return;
                        };
                        let auth_payload = format!("42[\"auth\",{token_json}]");
                        match post_packet(&sid_url, &auth_payload).await {
                            Ok(()) => auth_sent = true,
                            Err(err) => {
                                if !control.is_closed() {
                                    let msg = err.to_string();
                                    if msg.contains("rejected these credentials") {
                                        emit(EventNotice::AuthFailed(msg));
                                    } else {
                                        emit(EventNotice::Disconnected);
                                    }
                                }
                                return;
                            }
                        }
                    }
                }
                EnginePacket::SocketInit => {
                    authed = true;
                    if !control.is_closed() {
                        emit(EventNotice::Connected);
                    }
                }
                EnginePacket::SocketAuthFailed(msg) => {
                    if !control.is_closed() {
                        emit(EventNotice::AuthFailed(msg));
                    }
                    return;
                }
                EnginePacket::SocketEvent(ev) => {
                    if authed {
                        batch.push(ev);
                    }
                }
                EnginePacket::Open { .. } | EnginePacket::Ignore => {}
            }
        }
        if !batch.is_empty() && !control.is_closed() {
            emit(EventNotice::Events(batch));
        }
    }

    if !control.is_closed() {
        emit(EventNotice::Disconnected);
    }
}

pub(crate) fn parse_polling_payload(raw: &str) -> Vec<EnginePacket> {
    raw.split('\x1e')
        .filter(|part| !part.is_empty())
        .map(parse_engine_packet)
        .collect()
}

fn parse_engine_packet(packet: &str) -> EnginePacket {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct OpenPayload {
        sid: String,
        #[serde(default = "default_ping_interval")]
        ping_interval: u64,
        #[serde(default = "default_ping_timeout")]
        ping_timeout: u64,
    }
    fn default_ping_interval() -> u64 {
        25_000
    }
    fn default_ping_timeout() -> u64 {
        20_000
    }

    let mut chars = packet.chars();
    let Some(kind) = chars.next() else {
        return EnginePacket::Ignore;
    };
    let rest = chars.as_str();
    match kind {
        '0' => match serde_json::from_str::<OpenPayload>(rest) {
            Ok(open) => EnginePacket::Open {
                sid: open.sid,
                ping_interval_ms: open.ping_interval,
                ping_timeout_ms: open.ping_timeout,
            },
            Err(_) => EnginePacket::Ignore,
        },
        '1' => EnginePacket::Close,
        '2' => EnginePacket::Ping,
        '6' => EnginePacket::Noop,
        '4' => parse_socket_packet(rest),
        _ => EnginePacket::Ignore,
    }
}

fn parse_socket_packet(packet: &str) -> EnginePacket {
    let mut chars = packet.chars();
    let Some(kind) = chars.next() else {
        return EnginePacket::Ignore;
    };
    let rest = chars.as_str();
    match kind {
        '0' => EnginePacket::SocketConnect,
        '1' => EnginePacket::SocketDisconnect,
        '4' => EnginePacket::SocketError(rest.to_owned()),
        '2' => parse_socket_event(rest).unwrap_or(EnginePacket::Ignore),
        _ => EnginePacket::Ignore,
    }
}

pub(crate) fn parse_socket_event(json_array: &str) -> Option<EnginePacket> {
    let arr: Vec<Value> = serde_json::from_str(json_array).ok()?;
    let name = arr.first()?.as_str()?;
    let data = arr.get(1).cloned().unwrap_or(Value::Null);
    match name {
        "init" => Some(EnginePacket::SocketInit),
        "auth_failed" => {
            let msg = data
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Audiobookshelf rejected these credentials or the session has expired.")
                .to_owned();
            Some(EnginePacket::SocketAuthFailed(msg))
        }
        "item_added" => parse_event_item(data)
            .map(|item| EnginePacket::SocketEvent(ServerEvent::ItemsAdded(vec![item]))),
        "items_added" => {
            let items: Vec<Value> = serde_json::from_value(data).ok()?;
            let parsed: Vec<EventItem> = items.into_iter().filter_map(parse_event_item).collect();
            (!parsed.is_empty())
                .then_some(EnginePacket::SocketEvent(ServerEvent::ItemsAdded(parsed)))
        }
        "item_updated" => parse_event_item(data)
            .map(|item| EnginePacket::SocketEvent(ServerEvent::ItemsUpdated(vec![item]))),
        "items_updated" => {
            let items: Vec<Value> = serde_json::from_value(data).ok()?;
            let parsed: Vec<EventItem> = items.into_iter().filter_map(parse_event_item).collect();
            (!parsed.is_empty())
                .then_some(EnginePacket::SocketEvent(ServerEvent::ItemsUpdated(parsed)))
        }
        "item_removed" => parse_removed_item(data)
            .map(|item| EnginePacket::SocketEvent(ServerEvent::ItemsRemoved(vec![item]))),
        "items_removed" => {
            let items: Vec<Value> = serde_json::from_value(data).ok()?;
            let parsed: Vec<RemovedItem> =
                items.into_iter().filter_map(parse_removed_item).collect();
            (!parsed.is_empty())
                .then_some(EnginePacket::SocketEvent(ServerEvent::ItemsRemoved(parsed)))
        }
        "user_item_progress_updated" => parse_item_progress_event(data)
            .map(|p| EnginePacket::SocketEvent(ServerEvent::ProgressUpdated(vec![p]))),
        "user_updated" => parse_user_updated_event(data)
            .map(|p| EnginePacket::SocketEvent(ServerEvent::ProgressUpdated(p))),
        "user_session_closed" => {
            let sid = data
                .as_str()
                .map(str::to_owned)
                .or_else(|| data.get("id").and_then(Value::as_str).map(str::to_owned))?;
            Some(EnginePacket::SocketEvent(ServerEvent::SessionClosed(sid)))
        }
        "task_finished" => {
            let action = data.get("action").and_then(Value::as_str)?;
            let is_failed = data
                .get("isFailed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let library_id = data
                .get("data")
                .and_then(|d| d.get("libraryId"))
                .and_then(Value::as_str)?;
            if action == "library-scan" && !is_failed {
                Some(EnginePacket::SocketEvent(
                    ServerEvent::LibraryScanFinished {
                        library_id: library_id.to_owned(),
                    },
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_event_item(value: Value) -> Option<EventItem> {
    let item: Item = serde_json::from_value(value).ok()?;
    let library_id = item.library_id.clone();
    let media_type = item.media_type.clone();
    let is_missing = item.is_missing;
    let is_invalid = item.is_invalid;
    let duration = item.media.duration.unwrap_or(0.0).max(0.0);
    let progress = item.user_media_progress.as_ref().map(|p| RemoteProgress {
        library_item_id: if p.library_item_id.is_empty() {
            item.id.clone()
        } else {
            p.library_item_id.clone()
        },
        current_time: p.current_time,
        duration,
        is_finished: p.is_finished,
        last_update: p.last_update,
        device_name: None,
    });
    let book = item.into_book();
    Some(EventItem {
        library_id,
        media_type,
        is_missing,
        is_invalid,
        book,
        progress,
    })
}

fn parse_removed_item(value: Value) -> Option<RemovedItem> {
    if let Some(id) = value.as_str() {
        return (!id.is_empty()).then(|| RemovedItem {
            id: id.to_owned(),
            library_id: None,
        });
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RemovedPayload {
        id: String,
        #[serde(default)]
        library_id: Option<String>,
    }
    let parsed: RemovedPayload = serde_json::from_value(value).ok()?;
    (!parsed.id.is_empty()).then_some(RemovedItem {
        id: parsed.id,
        library_id: parsed.library_id,
    })
}

fn parse_item_progress_event(value: Value) -> Option<RemoteProgress> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Envelope {
        #[serde(default)]
        device_description: Option<String>,
        data: ProgressData,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProgressData {
        #[serde(default)]
        library_item_id: String,
        #[serde(default)]
        episode_id: Option<String>,
        #[serde(default)]
        media_item_type: Option<String>,
        #[serde(default)]
        current_time: f64,
        #[serde(default)]
        duration: f64,
        #[serde(default)]
        is_finished: bool,
        #[serde(default)]
        last_update: u64,
    }
    let env: Envelope = serde_json::from_value(value).ok()?;
    if env.data.episode_id.is_some()
        || env.data.media_item_type.as_deref() == Some("podcastEpisode")
        || env.data.library_item_id.is_empty()
    {
        return None;
    }
    Some(RemoteProgress {
        library_item_id: env.data.library_item_id,
        current_time: env.data.current_time,
        duration: env.data.duration,
        is_finished: env.data.is_finished,
        last_update: env.data.last_update,
        device_name: clean_device_description(env.device_description),
    })
}

fn parse_user_updated_event(value: Value) -> Option<Vec<RemoteProgress>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct UserPayload {
        #[serde(default)]
        media_progress: Vec<UserProgressEntry>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct UserProgressEntry {
        #[serde(default)]
        library_item_id: String,
        #[serde(default)]
        episode_id: Option<String>,
        #[serde(default)]
        media_item_type: Option<String>,
        #[serde(default)]
        current_time: f64,
        #[serde(default)]
        duration: f64,
        #[serde(default)]
        is_finished: bool,
        #[serde(default)]
        last_update: u64,
    }
    let user: UserPayload = serde_json::from_value(value).ok()?;
    let progress: Vec<RemoteProgress> = user
        .media_progress
        .into_iter()
        .filter(|p| {
            p.episode_id.is_none()
                && p.media_item_type.as_deref() != Some("podcastEpisode")
                && !p.library_item_id.is_empty()
        })
        .map(|p| RemoteProgress {
            library_item_id: p.library_item_id,
            current_time: p.current_time,
            duration: p.duration,
            is_finished: p.is_finished,
            last_update: p.last_update,
            device_name: None,
        })
        .collect();
    (!progress.is_empty()).then_some(progress)
}

fn clean_device_description(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let parts: Vec<&str> = raw
        .split(['/', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty() && !part.eq_ignore_ascii_case("null"))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_multi_packet_engine_io_payload_and_socket_events() {
        let raw = concat!(
            "0{\"sid\":\"abc\",\"pingInterval\":25000,\"pingTimeout\":20000}\x1e",
            "40{\"sid\":\"xyz\"}\x1e",
            "2\x1e",
            "42[\"init\",{\"userId\":\"u1\",\"username\":\"qa-a\"}]\x1e",
            "6"
        );
        let packets = parse_polling_payload(raw);
        assert_eq!(packets.len(), 5);
        assert!(matches!(
            &packets[0],
            EnginePacket::Open { sid, ping_interval_ms: 25_000, ping_timeout_ms: 20_000 } if sid == "abc"
        ));
        assert!(matches!(packets[1], EnginePacket::SocketConnect));
        assert!(matches!(packets[2], EnginePacket::Ping));
        assert!(matches!(packets[3], EnginePacket::SocketInit));
        assert!(matches!(packets[4], EnginePacket::Noop));
    }

    #[test]
    fn parses_item_events_with_socket_metadata_arrays() {
        let payload = json!([
            "items_added",
            [{
                "id": "book-1",
                "libraryId": "lib-1",
                "mediaType": "book",
                "addedAt": 1234,
                "media": {
                    "metadata": {
                        "title": "Dune",
                        "authors": [{"id": "a1", "name": "Frank Herbert"}],
                        "narrators": ["Scott Brick"],
                        "series": [{"id": "s1", "name": "Dune", "sequence": "1"}],
                        "genres": ["Sci-Fi"],
                        "publishedYear": "1965",
                        "language": "en"
                    },
                    "duration": 3600.0,
                    "coverPath": "/cover.jpg",
                    "numChapters": 10,
                    "numTracks": 2
                }
            }]
        ])
        .to_string();
        let Some(EnginePacket::SocketEvent(ServerEvent::ItemsAdded(items))) =
            parse_socket_event(&payload)
        else {
            panic!("expected ItemsAdded");
        };
        assert_eq!(items.len(), 1);
        let book = &items[0].book;
        assert_eq!(book.title, "Dune");
        assert_eq!(book.author, "Frank Herbert");
        assert_eq!(book.narrator, "Scott Brick");
        assert_eq!(book.series, "Dune #1");
        assert_eq!(book.series_base(), Some("Dune"));
        assert!(!book.ebook_only);
        assert!(book.has_cover);
    }

    #[test]
    fn parses_progress_and_auth_failed_and_cleans_null_device() {
        let prog = json!([
            "user_item_progress_updated",
            {
                "id": "p1",
                "sessionId": "s1",
                "deviceDescription": "null null / null",
                "data": {
                    "libraryItemId": "book-2",
                    "episodeId": null,
                    "mediaItemType": "book",
                    "currentTime": 42.5,
                    "duration": 120.0,
                    "isFinished": false,
                    "lastUpdate": 999
                }
            }
        ])
        .to_string();
        let Some(EnginePacket::SocketEvent(ServerEvent::ProgressUpdated(list))) =
            parse_socket_event(&prog)
        else {
            panic!("expected ProgressUpdated");
        };
        assert_eq!(list[0].library_item_id, "book-2");
        assert_eq!(list[0].current_time, 42.5);
        assert_eq!(list[0].device_name, None);

        let podcast_prog = json!([
            "user_item_progress_updated",
            {
                "deviceDescription": "Pixel 9 / Android",
                "data": {
                    "libraryItemId": "pod-1",
                    "episodeId": "ep-1",
                    "mediaItemType": "podcastEpisode",
                    "currentTime": 10.0,
                    "duration": 100.0
                }
            }
        ])
        .to_string();
        assert!(parse_socket_event(&podcast_prog).is_none());

        let auth_fail = json!(["auth_failed", {"message": "Invalid token"}]).to_string();
        assert!(matches!(
            parse_socket_event(&auth_fail),
            Some(EnginePacket::SocketAuthFailed(msg)) if msg == "Invalid token"
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_polling_transport_authenticates_receives_events_and_closes_cleanly() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel::<EventNotice>();
        let (srv_done_tx, srv_done_rx) = mpsc::channel::<Vec<String>>();

        let server = std::thread::spawn(move || {
            let mut seen_bodies = Vec::new();
            let mut poll_count = 0usize;
            let done = Arc::new(AtomicBool::new(false));
            let mut held = Vec::new();
            for stream in listener.incoming().take(12) {
                let mut stream = stream.unwrap();
                let (head, body) = read_http_request(&mut stream);
                let first = head.lines().next().unwrap_or("");
                if first.starts_with("GET ") && !first.contains("sid=") {
                    let payload =
                        "0{\"sid\":\"sid-1\",\"pingInterval\":25000,\"pingTimeout\":20000}";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                } else if first.starts_with("POST ") {
                    seen_bodies.push(body.to_owned());
                    let resp =
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                    stream.write_all(resp.as_bytes()).unwrap();
                    if body == "1" {
                        done.store(true, Ordering::Release);
                        break;
                    }
                } else if first.starts_with("GET ") && first.contains("sid=sid-1") {
                    poll_count += 1;
                    if poll_count >= 3 {
                        let done_flag = Arc::clone(&done);
                        held.push(std::thread::spawn(move || {
                            for _ in 0..100 {
                                if done_flag.load(Ordering::Acquire) {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(20));
                            }
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: 1\r\nConnection: close\r\n\r\n6";
                            let _ = stream.write_all(resp.as_bytes());
                        }));
                        continue;
                    }
                    let payload = match poll_count {
                        1 => "40{\"sid\":\"ns-1\"}".to_owned(),
                        _ => concat!(
                            "42[\"init\",{\"userId\":\"u1\",\"username\":\"qa-a\"}]\x1e",
                            "42[\"item_removed\",{\"id\":\"b9\",\"libraryId\":\"lib-1\"}]"
                        )
                        .to_owned(),
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                }
            }
            for handle in held {
                let _ = handle.join();
            }
            let _ = srv_done_tx.send(seen_bodies);
        });

        fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String) {
            let mut raw = Vec::new();
            let mut buf = [0u8; 1024];
            let header_end = loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    return (String::from_utf8_lossy(&raw).into_owned(), String::new());
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            };
            let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
            let content_len = head
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            let body_start = header_end + 4;
            while raw.len() < body_start + content_len {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let body = String::from_utf8_lossy(
                &raw[body_start..(body_start + content_len).min(raw.len())],
            )
            .into_owned();
            (head, body)
        }

        let session = crate::model::AuthSession {
            is_admin: Default::default(),
            server: format!("http://127.0.0.1:{port}"),
            username: "qa-a".into(),
            token: "secret-tok".into(),
        };
        let client = Client::authorized(&session).unwrap();
        let sub = client
            .subscribe_events(move |notice| {
                let _ = tx.send(notice);
            })
            .unwrap();

        let mut got_connected = false;
        let mut got_removed = false;
        for _ in 0..4 {
            match rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap() {
                EventNotice::Connected => got_connected = true,
                EventNotice::Events(evs) => {
                    if let Some(ServerEvent::ItemsRemoved(rem)) = evs.first() {
                        assert_eq!(rem[0].id, "b9");
                        got_removed = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        assert!(got_connected && got_removed);
        sub.close();

        let bodies = srv_done_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        server.join().unwrap();
        assert!(bodies.iter().any(|b| b == "40"));
        assert!(bodies.iter().any(|b| b == "42[\"auth\",\"secret-tok\"]"));
        assert!(bodies.iter().any(|b| b == "1"));
    }
}
