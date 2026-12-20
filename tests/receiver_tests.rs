//! End-to-end tests for network receiver playback, handoff, remote control,
//! loss/local return, auth isolation, and UI accessibility using isolated local
//! UPnP/DLNA MediaRenderer and Audiobookshelf servers on 127.0.0.1.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use hobel::App;
use open_audible::api::Client;
use open_audible::model::{Book, Chapter, Library};
use open_audible::receiver::{ReceiverDevice, discover_ssdp_at};
use open_audible::sources::SourceKind;
use open_audible::state::PlayerPanel;
use open_audible::{State, spec};

#[derive(Default)]
struct AbsState {
    open_sessions: HashSet<String>,
    closed_sessions: Vec<(String, Option<f64>)>,
    synced_positions: Vec<(String, f64)>,
    track_requests: Vec<(String, u32, bool, Option<String>, u16)>,
    next_session: u64,
}

struct MockAbsServer {
    addr: SocketAddr,
    state: Arc<Mutex<AbsState>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockAbsServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(AbsState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let s = state.clone();
        let flag = stop.clone();

        let handle = thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let s = s.clone();
                        thread::spawn(move || handle_abs_conn(stream, s));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            state,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for MockAbsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

type HttpRequest = (String, String, HashMap<String, String>, Vec<u8>);

fn read_http_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_owned();
            if key == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).ok()?;
    }
    Some((method, path, headers, body))
}

fn write_http_response(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle_abs_conn(mut stream: TcpStream, state: Arc<Mutex<AbsState>>) {
    let Some((method, target, headers, body)) = read_http_request(&mut stream) else {
        return;
    };
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    if method == "POST" && path == "/login" {
        let resp = serde_json::json!({
            "user": {
                "username": "alice",
                "token": "secret-token-alpha",
                "mediaProgress": [],
                "bookmarks": []
            }
        })
        .to_string();
        write_http_response(&mut stream, "200 OK", "application/json", resp.as_bytes());
        return;
    }

    if method == "POST" && path.starts_with("/api/items/") && path.ends_with("/play") {
        let mut guard = state.lock().unwrap();
        // ABS keeps one active session per user+device by closing earlier sessions.
        for prev in guard.open_sessions.drain().collect::<Vec<_>>() {
            guard.closed_sessions.push((prev, None));
        }
        guard.next_session += 1;
        let sid = format!("sess-{}", guard.next_session);
        guard.open_sessions.insert(sid.clone());
        let resp = serde_json::json!({
            "id": sid,
            "audioTracks": [
                {
                    "index": 1,
                    "contentUrl": "/api/items/book-1/file/1",
                    "duration": 120.0,
                    "startOffset": 0.0,
                    "mimeType": "audio/mpeg"
                },
                {
                    "index": 2,
                    "contentUrl": "/api/items/book-1/file/2",
                    "duration": 120.0,
                    "startOffset": 120.0,
                    "mimeType": "audio/mpeg"
                }
            ]
        })
        .to_string();
        write_http_response(&mut stream, "200 OK", "application/json", resp.as_bytes());
        return;
    }

    if method == "GET" && path.starts_with("/public/session/") {
        let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if segs.len() == 5 && segs[3] == "track" {
            let sid = segs[2].to_owned();
            let track_idx: u32 = segs[4].parse().unwrap_or(0);
            let has_auth_header = headers.contains_key("authorization");
            let query_opt = (!query.is_empty()).then(|| query.to_owned());
            let mut guard = state.lock().unwrap();
            let is_open = guard.open_sessions.contains(&sid);
            let status_code = if is_open { 200 } else { 404 };
            guard
                .track_requests
                .push((sid, track_idx, has_auth_header, query_opt, status_code));
            drop(guard);
            if is_open {
                write_http_response(&mut stream, "200 OK", "audio/mpeg", b"ID3-AUDIO-DATA");
            } else {
                write_http_response(&mut stream, "404 Not Found", "text/plain", b"closed");
            }
            return;
        }
    }

    if method == "POST" && path.starts_with("/api/session/") {
        let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if segs.len() == 4 {
            let sid = segs[2].to_owned();
            let action = segs[3];
            let parsed: serde_json::Value =
                serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
            let current = parsed.get("currentTime").and_then(|v| v.as_f64());
            let mut guard = state.lock().unwrap();
            if action == "sync" {
                if let Some(pos) = current {
                    guard.synced_positions.push((sid, pos));
                }
                write_http_response(&mut stream, "200 OK", "text/plain", b"OK");
                return;
            }
            if action == "close" {
                guard.open_sessions.remove(&sid);
                guard.closed_sessions.push((sid, current));
                write_http_response(&mut stream, "200 OK", "text/plain", b"OK");
                return;
            }
        }
    }

    if method == "PATCH" && path.starts_with("/api/me/progress/") {
        write_http_response(&mut stream, "200 OK", "text/plain", b"OK");
        return;
    }

    if method == "GET" && path.starts_with("/api/me/progress/") {
        write_http_response(&mut stream, "404 Not Found", "text/plain", b"not found");
        return;
    }

    write_http_response(&mut stream, "404 Not Found", "text/plain", b"not found");
}

struct ReceiverInner {
    transport: String,
    position_secs: f64,
    duration_secs: f64,
    current_uri: String,
    current_metadata: String,
    volume: u8,
    muted: bool,
    actions: Vec<String>,
    fetched_track_statuses: Vec<u16>,
}

impl Default for ReceiverInner {
    fn default() -> Self {
        Self {
            transport: "STOPPED".into(),
            position_secs: 0.0,
            duration_secs: 120.0,
            current_uri: String::new(),
            current_metadata: String::new(),
            volume: 40,
            muted: false,
            actions: Vec::new(),
            fetched_track_statuses: Vec::new(),
        }
    }
}

struct MockUpnpReceiver {
    http_addr: SocketAddr,
    ssdp_addr: SocketAddr,
    inner: Arc<Mutex<ReceiverInner>>,
    stop: Arc<AtomicBool>,
    http_handle: Option<thread::JoinHandle<()>>,
    ssdp_handle: Option<thread::JoinHandle<()>>,
}

impl MockUpnpReceiver {
    fn start(friendly_name: &str, udn: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let http_addr = listener.local_addr().unwrap();

        let ssdp = UdpSocket::bind("127.0.0.1:0").unwrap();
        ssdp.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let ssdp_addr = ssdp.local_addr().unwrap();

        let inner = Arc::new(Mutex::new(ReceiverInner::default()));
        let stop = Arc::new(AtomicBool::new(false));

        let name = friendly_name.to_owned();
        let udn = udn.to_owned();
        let inner_http = inner.clone();
        let stop_http = stop.clone();
        let http_handle = thread::spawn(move || {
            while !stop_http.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let inner = inner_http.clone();
                        let name = name.clone();
                        let udn = udn.clone();
                        thread::spawn(move || handle_upnp_conn(stream, inner, &name, &udn));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let stop_ssdp = stop.clone();
        let location = format!("http://{http_addr}/description.xml");
        let ssdp_handle = thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while !stop_ssdp.load(Ordering::Relaxed) {
                if let Ok((len, peer)) = ssdp.recv_from(&mut buf)
                    && let Ok(text) = std::str::from_utf8(&buf[..len])
                    && text.starts_with("M-SEARCH")
                {
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLOCATION: {location}\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\nUSN: uuid:mock-renderer\r\n\r\n"
                    );
                    let _ = ssdp.send_to(reply.as_bytes(), peer);
                }
            }
        });

        Self {
            http_addr,
            ssdp_addr,
            inner,
            stop,
            http_handle: Some(http_handle),
            ssdp_handle: Some(ssdp_handle),
        }
    }

    fn device_url(&self) -> String {
        format!("http://{}/description.xml", self.http_addr)
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.http_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.ssdp_handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MockUpnpReceiver {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .map(str::to_owned)
}

fn handle_upnp_conn(
    mut stream: TcpStream,
    inner: Arc<Mutex<ReceiverInner>>,
    name: &str,
    udn: &str,
) {
    let Some((method, path, headers, body)) = read_http_request(&mut stream) else {
        return;
    };
    if method == "GET" && path == "/description.xml" {
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>{name}</friendlyName>
    <manufacturer>OpenAudible Lab</manufacturer>
    <modelName>VirtualRenderer</modelName>
    <UDN>{udn}</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:AVTransport</serviceId>
        <SCPDURL>/upnp/AVTransport.xml</SCPDURL>
        <controlURL>/upnp/control/AVTransport</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:RenderingControl</serviceId>
        <SCPDURL>/upnp/RenderingControl.xml</SCPDURL>
        <controlURL>/upnp/control/RenderingControl</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#
        );
        write_http_response(
            &mut stream,
            "200 OK",
            "text/xml; charset=\"utf-8\"",
            xml.as_bytes(),
        );
        return;
    }

    let soap_action = headers
        .get("soapaction")
        .map(|s| s.trim_matches('"').to_owned())
        .unwrap_or_default();
    let action = soap_action.rsplit('#').next().unwrap_or("");
    let body_str = String::from_utf8_lossy(&body);

    if path == "/upnp/control/AVTransport" {
        let mut guard = inner.lock().unwrap();
        guard.actions.push(action.to_owned());
        match action {
            "SetAVTransportURI" => {
                guard.current_uri = xml_tag_text(&body_str, "CurrentURI").unwrap_or_default();
                guard.current_metadata =
                    xml_tag_text(&body_str, "CurrentURIMetaData").unwrap_or_default();
                guard.position_secs = 0.0;
                let uri = guard.current_uri.clone();
                drop(guard);
                // Actually fetch the stream URL as a real UPnP renderer does (with NO user token).
                let status = ureq::get(&uri)
                    .config()
                    .http_status_as_error(false)
                    .build()
                    .call()
                    .map(|r| r.status().as_u16())
                    .unwrap_or(0);
                inner.lock().unwrap().fetched_track_statuses.push(status);
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, "");
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "Play" => {
                guard.transport = "PLAYING".into();
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, "");
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "Pause" => {
                guard.transport = "PAUSED_PLAYBACK".into();
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, "");
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "Stop" => {
                guard.transport = "STOPPED".into();
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, "");
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "Seek" => {
                if let Some(target) = xml_tag_text(&body_str, "Target")
                    && let Some(secs) = open_audible::receiver::parse_upnp_time(&target)
                {
                    guard.position_secs = secs;
                }
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, "");
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "GetTransportInfo" => {
                let args = format!(
                    "<CurrentTransportState>{}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>",
                    guard.transport
                );
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, &args);
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "GetPositionInfo" => {
                let rel = open_audible::receiver::format_upnp_time(guard.position_secs);
                let dur = open_audible::receiver::format_upnp_time(guard.duration_secs);
                let args = format!(
                    "<Track>1</Track><TrackDuration>{dur}</TrackDuration><TrackURI>{}</TrackURI><RelTime>{rel}</RelTime><AbsTime>{rel}</AbsTime>",
                    guard.current_uri
                );
                let resp = soap_ok("urn:schemas-upnp-org:service:AVTransport:1", action, &args);
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            _ => write_http_response(
                &mut stream,
                "500 Internal Server Error",
                "text/plain",
                b"unknown",
            ),
        }
        return;
    }

    if path == "/upnp/control/RenderingControl" {
        let mut guard = inner.lock().unwrap();
        match action {
            "GetVolume" => {
                let args = format!("<CurrentVolume>{}</CurrentVolume>", guard.volume);
                let resp = soap_ok(
                    "urn:schemas-upnp-org:service:RenderingControl:1",
                    action,
                    &args,
                );
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "SetVolume" => {
                if let Some(val) = xml_tag_text(&body_str, "DesiredVolume")
                    && let Ok(vol) = val.parse::<u8>()
                {
                    guard.volume = vol.min(100);
                }
                let resp = soap_ok(
                    "urn:schemas-upnp-org:service:RenderingControl:1",
                    action,
                    "",
                );
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "GetMute" => {
                let args = format!("<CurrentMute>{}</CurrentMute>", u8::from(guard.muted));
                let resp = soap_ok(
                    "urn:schemas-upnp-org:service:RenderingControl:1",
                    action,
                    &args,
                );
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            "SetMute" => {
                if let Some(val) = xml_tag_text(&body_str, "DesiredMute") {
                    guard.muted = val == "1" || val.eq_ignore_ascii_case("true");
                }
                let resp = soap_ok(
                    "urn:schemas-upnp-org:service:RenderingControl:1",
                    action,
                    "",
                );
                write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/xml; charset=\"utf-8\"",
                    resp.as_bytes(),
                );
            }
            _ => write_http_response(
                &mut stream,
                "500 Internal Server Error",
                "text/plain",
                b"unknown",
            ),
        }
        return;
    }

    write_http_response(&mut stream, "404 Not Found", "text/plain", b"not found");
}

fn soap_ok(service_type: &str, action: &str, body_args: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:{action}Response xmlns:u="{service_type}">{body_args}</u:{action}Response></s:Body></s:Envelope>"#
    )
}

fn state_with_server_book(abs_url: &str, position: f64) -> State {
    let account = pollster::block_on(async {
        Client::new(abs_url)
            .unwrap()
            .login("alice", "pw")
            .await
            .unwrap()
    });
    let library = Library {
        id: "lib-1".into(),
        name: "Audiobooks".into(),
        media_type: "book".into(),
        folders: Vec::new(),
    };
    let raw_book = Book {
        id: "book-1".into(),
        source_id: String::new(),
        source_name: String::new(),
        source_kind: SourceKind::Server,
        remote_id: Some("book-1".into()),
        title: "Starlight Signal".into(),
        author: "A. Narrator".into(),
        narrator: "B. Voice".into(),
        description: String::new(),
        series: String::new(),
        genres: Vec::new(),
        year: String::new(),
        language: "en".into(),
        ebook_only: false,
        duration: 240.0,
        has_cover: false,
        chapter_count: 2,
        chapters: vec![
            Chapter {
                id: 1,
                start: 0.0,
                end: 120.0,
                title: "Part One".into(),
            },
            Chapter {
                id: 2,
                start: 120.0,
                end: 240.0,
                title: "Part Two".into(),
            },
        ],
        position,
        finished: false,
        added_at: 1_000,
        last_listened_at: 0,
        episode_id: None,
        authors: Vec::new(),
        narrators: Vec::new(),
        series_entries: Vec::new(),
        ebook_file: None,
        ebook_format: None,
        ebook_progress: 0.0,
        ebook_location: None,
        last_read_at: 0,
    };

    let mut state = State::default();
    state.onboarding.open = false;
    let source_id =
        state.add_server_source_from_catalog("Lab ABS".into(), account, library, vec![raw_book]);
    let loaded_id = format!("{source_id}:book-1");
    let book = state.book(&loaded_id).unwrap().clone();
    state.player.load_standby(book, position, 0.0);
    state.open_player();
    state
}

fn wait_until(app: &mut hobel::test::TestApp<State>, pred: impl Fn(&State) -> bool) {
    for _ in 0..120 {
        app.settle();
        if pred(app.state()) {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("condition timed out");
}

#[test]
fn ssdp_discovery_handoff_control_seek_track_advance_and_volume() {
    let abs = MockAbsServer::start();
    let rx = MockUpnpReceiver::start("Living Room Cast", "uuid:living-room-1");

    let discovered = discover_ssdp_at(rx.ssdp_addr, 400);
    assert_eq!(discovered.len(), 1);
    let device: ReceiverDevice = discovered[0].clone();
    assert_eq!(device.friendly_name, "Living Room Cast");

    let mut state = state_with_server_book(&abs.base_url(), 45.0);
    state.receiver.discovered = vec![device.clone()];

    let mut app = hobel::test::TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();

    app.runtime_mut().update(move |s, tx| {
        s.select_receiver(device.clone(), tx);
    });
    wait_until(&mut app, |s| {
        s.receiver.active.is_some() && s.player.is_remote()
    });

    // Active session on ABS + zero token leakage to receiver.
    {
        let abs_guard = abs.state.lock().unwrap();
        assert_eq!(abs_guard.open_sessions.len(), 1);
        assert_eq!(abs_guard.track_requests.len(), 1);
        let (sid, track_idx, has_auth, query, status) = &abs_guard.track_requests[0];
        assert_eq!(sid, "sess-1");
        assert_eq!(*track_idx, 1);
        assert!(!has_auth, "receiver must never send user Authorization");
        assert!(
            query.is_none(),
            "receiver stream URL must not carry ?token="
        );
        assert_eq!(*status, 200);
    }
    {
        let rx_guard = rx.inner.lock().unwrap();
        assert_eq!(rx_guard.transport, "STOPPED");
        assert!(!rx_guard.current_uri.contains("secret-token-alpha"));
        assert!(!rx_guard.current_metadata.contains("secret-token-alpha"));
        assert!(
            rx_guard
                .current_uri
                .ends_with("/public/session/sess-1/track/1")
        );
        assert_eq!(rx_guard.fetched_track_statuses, vec![200]);
    }

    // Remote play, pause, then seek across track boundary into track 2 (150s -> track 2 at 30s).
    app.runtime_mut().update(|s, tx| {
        s.toggle_play(tx);
    });
    wait_until(&mut app, |_| {
        rx.inner.lock().unwrap().transport == "PLAYING"
    });
    assert!(app.state().player.is_playing());

    app.runtime_mut().update(|s, tx| {
        s.toggle_play(tx);
    });
    wait_until(&mut app, |_| {
        rx.inner.lock().unwrap().transport == "PAUSED_PLAYBACK"
    });
    assert!(!app.state().player.is_playing());

    app.runtime_mut().update(|s, tx| {
        s.player.seek(150.0);
        s.playback_changed(tx);
    });
    wait_until(&mut app, |_| {
        rx.inner
            .lock()
            .unwrap()
            .current_uri
            .ends_with("/public/session/sess-1/track/2")
    });
    assert_eq!(app.state().receiver.active.as_ref().unwrap().track_index, 1);

    // Volume & mute commands reach RenderingControl.
    app.runtime_mut().update(|s, tx| {
        s.set_receiver_volume(75, tx);
        s.toggle_receiver_mute(tx);
    });
    wait_until(&mut app, |_| {
        let g = rx.inner.lock().unwrap();
        g.volume == 75 && g.muted
    });

    // Multi-track auto-advance when receiver reports STOPPED at end of track 1.
    app.runtime_mut().update(|s, tx| {
        s.player.seek(118.0);
        s.player.play(tx.clock());
        s.playback_changed(tx);
    });
    wait_until(&mut app, |_| {
        let g = rx.inner.lock().unwrap();
        g.current_uri.ends_with("/public/session/sess-1/track/1") && g.transport == "PLAYING"
    });
    {
        let mut g = rx.inner.lock().unwrap();
        g.position_secs = 119.0;
        g.transport = "STOPPED".into();
    }
    app.advance(2.0);
    wait_until(&mut app, |_| {
        let g = rx.inner.lock().unwrap();
        g.current_uri.ends_with("/public/session/sess-1/track/2") && g.transport == "PLAYING"
    });
}

#[test]
fn explicit_disconnect_and_receiver_loss_return_to_local_at_position() {
    let abs = MockAbsServer::start();
    let rx1 = MockUpnpReceiver::start("Office Speaker", "uuid:office-1");
    let dev1 = discover_ssdp_at(rx1.ssdp_addr, 400).pop().unwrap();

    let mut state = state_with_server_book(&abs.base_url(), 65.0);
    state.receiver.discovered = vec![dev1.clone()];

    let mut app = hobel::test::TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();

    app.runtime_mut().update(move |s, tx| {
        s.select_receiver(dev1.clone(), tx);
    });
    wait_until(&mut app, |s| s.receiver.active.is_some());

    // Explicit disconnect while paused returns to standby at exact position and closes ABS session.
    app.runtime_mut().update(|s, tx| {
        s.disconnect_receiver(true, tx);
    });
    wait_until(&mut app, |_| {
        rx1.inner.lock().unwrap().transport == "STOPPED"
            && abs.state.lock().unwrap().open_sessions.is_empty()
    });
    assert!(app.state().receiver.active.is_none());
    assert!(app.state().player.is_standby());
    assert!((app.state().player.position() - 65.0).abs() < 1.0);

    // Closed session stream URL now returns 404 (auth isolation after disconnect).
    let closed_resp = ureq::get(&format!("{}/public/session/sess-1/track/1", abs.base_url()))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .unwrap();
    assert_eq!(closed_resp.status().as_u16(), 404);

    // Reconnect to a second receiver, start playing, then abruptly kill the receiver.
    let mut rx2 = MockUpnpReceiver::start("Kitchen Speaker", "uuid:kitchen-2");
    let dev2 = discover_ssdp_at(rx2.ssdp_addr, 400).pop().unwrap();
    app.runtime_mut().update(move |s, tx| {
        s.player.seek(92.0);
        s.select_receiver(dev2.clone(), tx);
    });
    wait_until(&mut app, |s| s.receiver.active.is_some());
    app.runtime_mut().update(|s, tx| {
        s.toggle_play(tx);
    });
    wait_until(&mut app, |s| s.player.is_playing());

    rx2.shutdown();
    for _ in 0..10 {
        app.advance(2.0);
        thread::sleep(Duration::from_millis(40));
        app.settle();
        if app.state().receiver.active.is_none() {
            break;
        }
    }
    assert!(
        app.state().receiver.active.is_none(),
        "receiver loss disconnects active receiver"
    );
    assert!(
        app.state().player.is_standby() && !app.state().player.is_playing(),
        "unexpected receiver loss returns to local paused standby without blasting speakers"
    );
    assert!((app.state().player.position() - 92.0).abs() < 5.0);
    wait_until(&mut app, |_| {
        abs.state.lock().unwrap().open_sessions.is_empty()
    });
}

#[test]
fn sign_out_revokes_receiver_playback_and_closes_public_session() {
    let abs = MockAbsServer::start();
    let rx = MockUpnpReceiver::start("Bedroom Speaker", "uuid:bedroom-1");
    let dev = discover_ssdp_at(rx.ssdp_addr, 400).pop().unwrap();

    let mut state = state_with_server_book(&abs.base_url(), 30.0);
    let source_id = state.server_sources[0].id.clone();
    state.receiver.discovered = vec![dev.clone()];

    let mut app = hobel::test::TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();

    app.runtime_mut().update(move |s, tx| {
        s.select_receiver(dev.clone(), tx);
    });
    wait_until(&mut app, |s| s.receiver.active.is_some());

    // Sign out of Account A while casting.
    app.runtime_mut().update(move |s, tx| {
        s.request_sign_out(&source_id);
        s.confirm_account_action(tx);
    });
    wait_until(&mut app, |_| {
        rx.inner.lock().unwrap().transport == "STOPPED"
            && abs.state.lock().unwrap().open_sessions.is_empty()
    });
    assert!(app.state().receiver.active.is_none());
    assert!(app.state().player.book().is_none());

    // Receiver can no longer fetch audio for the revoked session.
    let resp = ureq::get(&format!("{}/public/session/sess-1/track/1", abs.base_url()))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 404);
}

#[test]
fn audio_output_ui_separates_receivers_from_device_routes_and_passes_a11y() {
    let mut rx = MockUpnpReceiver::start("Studio Display", "uuid:studio-1");
    let rx_url = rx.device_url();
    let dev = discover_ssdp_at(rx.ssdp_addr, 400).pop().unwrap();

    for size in [(320.0, 640.0), (390.0, 844.0), (1280.0, 800.0)] {
        let mut state = State::default();
        state.scene("now-playing");
        state.receiver.discovered = vec![dev.clone()];
        let mut app = hobel::test::TestApp::new(size, state, spec().view).scale(1.0);
        app.settle();

        app.tap_key("now-audio-route");
        app.settle();
        assert_eq!(app.state().player_panel, PlayerPanel::AudioOutput);
        assert!(app.find_text("Network Receivers (UPnP / DLNA)").is_some());
        assert!(app.find_text("This Device").is_some());
        assert!(app.find_text("Studio Display").is_some());
        assert!(
            app.find_text("Demo books play locally only. Connect an Audiobookshelf server to play on a network receiver.")
                .is_some()
        );
        app.key("receiver-url-input");
        app.key("receiver-url-connect");
        app.assert_a11y_guidelines();
    }

    // Manual URL probe on a server book connects cleanly through the real HTTP description endpoint.
    let abs = MockAbsServer::start();
    let state = state_with_server_book(&abs.base_url(), 10.0);
    let mut app = hobel::test::TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();
    app.tap_key("now-audio-route");
    app.settle();
    app.runtime_mut().update(move |s, tx| {
        s.receiver.url_input.text = rx_url.clone();
        s.connect_receiver_url(tx);
    });
    wait_until(&mut app, |s| s.receiver.active.is_some());
    assert!(
        app.find_key("now-receiver-pill").is_some()
            || app.find_key("receiver-active-card").is_some()
    );
    rx.shutdown();
}

#[test]
fn live_abs_cast_session_track_url_sync_close_and_revocation() {
    if std::env::var_os("OPENAUDIBLE_REQUIRE_LIVE").is_some()
        && std::env::var("OPENAUDIBLE_TEST_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
            .is_none()
    {
        panic!("OPENAUDIBLE_REQUIRE_LIVE is set without OPENAUDIBLE_TEST_PASSWORD");
    }
    let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to run live ABS receiver session tests.");
        return;
    };
    let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
        .expect("Set OPENAUDIBLE_TEST_SERVER to an isolated ABS instance");
    let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "qa-a".into());
    let wanted_lib = std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY").ok();

    pollster::block_on(async {
        let account = Client::new(&server)
            .unwrap()
            .login(&username, &password)
            .await
            .unwrap();
        let client = Client::authorized(&account.session).unwrap();
        let libraries = client.fetch_libraries().await.unwrap();
        let library = libraries
            .iter()
            .find(|l| {
                l.media_type == "book" && wanted_lib.as_deref().is_none_or(|name| l.name == name)
            })
            .expect("audiobook library present");
        let books = client.fetch_library_items(&library.id).await.unwrap();
        let book = books
            .iter()
            .find(|b| !b.ebook_only && b.duration > 0.0)
            .expect("playable book present");

        let session = client.start_cast_session(&book.id).await.unwrap();
        assert!(!session.id.is_empty());
        assert!(!session.audio_tracks.is_empty());

        let first_track = &session.audio_tracks[0];
        let abs_index = first_track.index.unwrap_or(1);
        let track_url = client
            .public_session_track_url(&session.id, abs_index)
            .unwrap();
        open_audible::receiver::assert_stream_url_isolated(&track_url).unwrap();
        assert!(!track_url.contains(&account.session.username));
        assert!(!track_url.contains("token="));

        // Unauthenticated GET (exact path a UPnP/DLNA receiver fetches) must succeed while open.
        let mut open_resp = ureq::get(&track_url)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .unwrap();
        let open_status = open_resp.status().as_u16();
        let open_bytes = open_resp.body_mut().read_to_vec().unwrap();
        assert!(
            (200..300).contains(&open_status),
            "expected 2xx from {track_url}, got {open_status}"
        );
        assert!(!open_bytes.is_empty(), "expected non-empty track audio");

        // Session sync & close via ABS endpoints.
        let sync_pos = (book.duration * 0.25).clamp(1.0, book.duration.max(1.0));
        client
            .sync_play_session(
                &session.id,
                &open_audible::api::sessions::SessionSyncPayload {
                    current_time: sync_pos,
                    duration: book.duration,
                    time_listened: 5.0,
                },
            )
            .await
            .unwrap();
        let close_pos = (sync_pos + 2.0).min(book.duration.max(sync_pos + 2.0));
        client
            .close_play_session(
                &session.id,
                Some(&open_audible::api::sessions::SessionSyncPayload {
                    current_time: close_pos,
                    duration: book.duration,
                    time_listened: 2.0,
                }),
            )
            .await
            .unwrap();

        // Unauthenticated GET after close must be rejected (session revoked).
        let closed_resp = ureq::get(&track_url)
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .unwrap();
        let closed_status = closed_resp.status().as_u16();
        assert_eq!(
            closed_status, 404,
            "expected 404 after close_play_session on {track_url}, got {closed_status}"
        );

        let reloaded = Client::new(&server)
            .unwrap()
            .login(&username, &password)
            .await
            .unwrap();
        let mut check_book = book.clone();
        reloaded.apply_progress(&mut check_book);
        assert!(
            (check_book.position - close_pos).abs() < 1.0,
            "expected persisted close position ~{close_pos}, got {}",
            check_book.position
        );
        eprintln!(
            "live ABS 2.38.0 verified: book={} tracks={} track0.index={:?} open_status={} bytes={} close_pos={:.2} persisted={:.2} closed_status={}",
            book.id,
            session.audio_tracks.len(),
            first_track.index,
            open_status,
            open_bytes.len(),
            close_pos,
            check_book.position,
            closed_status,
        );
    });
}
