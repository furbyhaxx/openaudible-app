use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use hobel::connectivity::{NetworkKind, NetworkStatus};
use hobel::test::TestApp;
use hobel_kit::PullToRefreshPhase;

use crate::State;
use crate::api::events::{EventItem, EventNotice, RemoteProgress, ServerEvent};
use crate::downloads::{RemoteTrack, Store};
use crate::i18n::LanguageMode;
use crate::local::{GroupingMode, LocalSourceConfig};
use crate::model::{AuthSession, Book, BookFilter, demo_books};
use crate::sources::{ServerSourceConfig, SourceKind, SourceStatus};
use crate::spec;
use crate::state::download_manager::Downloads;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "oa-src-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let full = self.0.join(rel);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wav_bytes(seconds: f64) -> Vec<u8> {
    let sample_rate: u32 = 8_000;
    let samples = (f64::from(sample_rate) * seconds).round() as u32;
    let data_bytes = samples * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.resize(44 + data_bytes as usize, 0);
    out
}

fn abs_items_json(books: &[(&str, &str, &str)]) -> String {
    let items: Vec<String> = books
        .iter()
        .enumerate()
        .map(|(idx, (id, title, author))| {
            format!(
                r#"{{
                    "id": "{id}",
                    "addedAt": {},
                    "media": {{
                        "duration": 1800.0,
                        "metadata": {{
                            "title": "{title}",
                            "authorName": "{author}",
                            "narratorName": "Voice Actor",
                            "genres": ["Fiction"]
                        }}
                    }}
                }}"#,
                10_000 - idx
            )
        })
        .collect();
    format!(
        r#"{{"results":[{}],"total":{}}}"#,
        items.join(","),
        items.len()
    )
}

struct MockServer {
    base_url: String,
    items_fetches: Arc<AtomicUsize>,
    gate: Arc<(Mutex<bool>, Condvar)>,
    stop: Arc<AtomicBool>,
}

impl MockServer {
    fn start(items_body: String, fail_status: Option<(u16, String)>, gated: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let items_fetches = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((Mutex::new(!gated), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let fetches_bg = items_fetches.clone();
        let gate_bg = gate.clone();
        let stop_bg = stop.clone();

        std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");

                        if path.starts_with("/socket.io") {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            continue;
                        }

                        if let Some((code, msg)) = &fail_status {
                            let reply = format!(
                                "HTTP/1.1 {code} Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
                                msg.len()
                            );
                            let _ = stream.write_all(reply.as_bytes());
                            continue;
                        }

                        let (status, body) = if path.starts_with("/api/authorize") {
                            (
                                "200 OK",
                                r#"{"user":{"id":"u1","username":"qa","token":"tok","type":"user","mediaProgress":[],"bookmarks":[]}}"#.to_owned(),
                            )
                        } else if path == "/api/libraries" {
                            (
                                "200 OK",
                                r#"{"libraries":[{"id":"lib-1","name":"Audiobooks","mediaType":"book"}]}"#.to_owned(),
                            )
                        } else if path.starts_with("/api/libraries/lib-1/items") {
                            let (lock, cvar) = &*gate_bg;
                            let mut open = lock.lock().unwrap();
                            while !*open && !stop_bg.load(Ordering::Acquire) {
                                let (guard, _) = cvar
                                    .wait_timeout(open, std::time::Duration::from_millis(20))
                                    .unwrap();
                                open = guard;
                            }
                            fetches_bg.fetch_add(1, Ordering::AcqRel);
                            ("200 OK", items_body.clone())
                        } else {
                            ("404 Not Found", "{}".to_owned())
                        };

                        let reply = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(reply.as_bytes());
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            items_fetches,
            gate,
            stop,
        }
    }

    fn release(&self) {
        let (lock, cvar) = &*self.gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }

    fn items_fetch_count(&self) -> usize {
        self.items_fetches.load(Ordering::Acquire)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.release();
    }
}

struct AppHarness {
    app: TestApp<State>,
    rx: std::sync::mpsc::Receiver<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>,
}

impl AppHarness {
    fn new(mut state: State, size: (f32, f32)) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        state.storage.test_ui = Some(tx);
        let mut app = TestApp::new(size, state, spec().view);
        app.settle();
        Self { app, rx }
    }

    fn drain(&mut self) {
        let mut ran = false;
        while let Ok(cb) = self.rx.try_recv() {
            self.app.runtime_mut().update(|s, tx| cb(s, tx));
            ran = true;
        }
        if ran {
            self.app.settle();
        }
    }

    fn wait_until(&mut self, mut pred: impl FnMut(&State) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        while std::time::Instant::now() < deadline {
            self.drain();
            if pred(self.app.state()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.drain();
        assert!(
            pred(self.app.state()),
            "timed out waiting for state predicate"
        );
    }
}

fn wifi_online() -> NetworkStatus {
    NetworkStatus {
        online: true,
        kind: NetworkKind::Wifi,
        metered: false,
    }
}

fn cellular_online() -> NetworkStatus {
    NetworkStatus {
        online: true,
        kind: NetworkKind::Cellular,
        metered: true,
    }
}

fn offline_status() -> NetworkStatus {
    NetworkStatus {
        online: false,
        kind: NetworkKind::None,
        metered: false,
    }
}

fn make_server_cfg(id: &str, name: &str, url: &str, enabled: bool) -> ServerSourceConfig {
    ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: id.into(),
        name: name.into(),
        server: url.into(),
        username: "qa".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Audiobooks".into()),
        enabled,
    }
}

fn make_session(url: &str) -> AuthSession {
    AuthSession {
        refresh_token: None,
        server: url.into(),
        username: "qa".into(),
        token: "tok".into(),
        is_admin: false,
    }
}

fn make_book(id: &str, source_id: &str, kind: SourceKind, title: &str, author: &str) -> Book {
    let mut book = demo_books().remove(0);
    book.id = id.into();
    book.source_id = source_id.into();
    book.source_name = source_id.into();
    book.source_kind = kind;
    book.remote_id = (kind == SourceKind::Server).then(|| {
        id.strip_prefix(&format!("{source_id}:"))
            .unwrap_or(id)
            .into()
    });
    book.title = title.into();
    book.author = author.into();
    book.duration = 1800.0;
    book.position = 0.0;
    book.finished = false;
    book.last_listened_at = 0;
    book
}

fn pin_complete_book(store: &Store, book: &Book) {
    let tracks = vec![RemoteTrack {
        content_url: format!("/api/items/{}/file/0", book.id),
        start_offset: 0.0,
        duration: book.duration,
        mime_type: "audio/mp4".into(),
        size: 16,
    }];
    assert!(store.track_book(book, &tracks, true, 1));
    let (_, dest) = store.part_and_final(&book.id, 0).unwrap();
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(&dest, vec![b'a'; 16]).unwrap();
    store.finish_track(&book.id, 0, 16).unwrap();
}

#[test]
fn refresh_finishes_once_across_slow_fast_local_no_creds_failed_and_paused_sources() {
    let slow = MockServer::start(
        abs_items_json(&[("slow-1", "Slow Book", "Slow Author")]),
        None,
        true,
    );
    let fast = MockServer::start(
        abs_items_json(&[
            ("fast-1", "Fast Book One", "Fast Author"),
            ("fast-2", "Fast Book Two", "Fast Author"),
        ]),
        None,
        false,
    );
    let failing = MockServer::start(
        String::new(),
        Some((500, "Server exploded during refresh".into())),
        false,
    );

    let local_dir = TempDir::new("local-ok");
    local_dir.write("Local Author/Local Book/01.wav", &wav_bytes(1.5));

    let mut state = State::default();
    state.onboarding.open = false;
    state.network_status = wifi_online();

    state.local_sources.push(LocalSourceConfig {
        id: "local-ok".into(),
        name: "Local OK".into(),
        path: local_dir.0.to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    state.local_sources.push(LocalSourceConfig {
        id: "local-paused".into(),
        name: "Local Paused".into(),
        path: "/nonexistent/paused".into(),
        grouping: GroupingMode::Auto,
        enabled: false,
    });
    state.source_books.insert(
        "local-paused".into(),
        vec![make_book(
            "lp-1",
            "local-paused",
            SourceKind::Local,
            "Paused Local Book",
            "Author",
        )],
    );
    state
        .source_statuses
        .insert("local-paused".into(), SourceStatus::Ready { count: 1 });

    state.server_sources.push(make_server_cfg(
        "srv-slow",
        "Slow ABS",
        &slow.base_url,
        true,
    ));
    state.server_sources.push(make_server_cfg(
        "srv-fast",
        "Fast ABS",
        &fast.base_url,
        true,
    ));
    state.server_sources.push(make_server_cfg(
        "srv-fail",
        "Failing ABS",
        &failing.base_url,
        true,
    ));
    state.server_sources.push(make_server_cfg(
        "srv-nocreds",
        "Signed Out ABS",
        "http://127.0.0.1:1",
        true,
    ));
    state.server_sources.push(make_server_cfg(
        "srv-paused",
        "Paused ABS",
        "http://127.0.0.1:1",
        false,
    ));

    state
        .server_sessions
        .insert("srv-slow".into(), make_session(&slow.base_url));
    state
        .server_sessions
        .insert("srv-fast".into(), make_session(&fast.base_url));
    state
        .server_sessions
        .insert("srv-fail".into(), make_session(&failing.base_url));
    state.source_books.insert(
        "srv-paused".into(),
        vec![make_book(
            "srv-paused:b1",
            "srv-paused",
            SourceKind::Server,
            "Paused Server Book",
            "Author",
        )],
    );
    state
        .source_statuses
        .insert("srv-paused".into(), SourceStatus::Ready { count: 1 });

    let mut harness = AppHarness::new(state, (390.0, 844.0));
    harness
        .app
        .runtime_mut()
        .update(|s, tx| s.refresh_all_sources(tx));
    assert_eq!(
        harness.app.state().refresh.phase(),
        PullToRefreshPhase::Refreshing
    );

    // Wait until fast, fail, and local finish; slow is still blocked on the barrier.
    harness.wait_until(|s| {
        matches!(
            s.source_statuses.get("srv-fast"),
            Some(SourceStatus::Ready { count: 2 })
        ) && matches!(
            s.source_statuses.get("srv-fail"),
            Some(SourceStatus::Error(_))
        ) && matches!(
            s.source_statuses.get("srv-nocreds"),
            Some(SourceStatus::Error(_))
        ) && matches!(
            s.source_statuses.get("local-ok"),
            Some(SourceStatus::Ready { count: 1 })
        )
    });

    assert_eq!(
        harness.app.state().refresh.phase(),
        PullToRefreshPhase::Refreshing,
        "spinner must stay active while slow server is still running"
    );
    assert_eq!(harness.app.state().active_refresh_count(), 1);

    // Paused sources must keep their cached index and Ready status intact even if called directly.
    harness.app.runtime_mut().update(|s, tx| {
        s.scan_local_source("local-paused", tx);
        s.refresh_server_source("srv-paused", tx);
    });
    assert_eq!(harness.app.state().source_books["local-paused"].len(), 1);
    assert_eq!(harness.app.state().source_books["srv-paused"].len(), 1);
    assert_eq!(
        harness.app.state().source_statuses.get("local-paused"),
        Some(&SourceStatus::Ready { count: 1 })
    );
    assert_eq!(
        harness.app.state().source_statuses.get("srv-paused"),
        Some(&SourceStatus::Ready { count: 1 })
    );

    // Settings UI disables refresh for paused sources.
    harness.app.tap_key("Profile");
    harness.app.settle();
    let a11y = harness.app.runtime().accessibility_json();
    let node_states = |key: &str| -> Vec<String> {
        fn find_states(v: &serde_json::Value, key: &str) -> Option<Vec<String>> {
            if v.get("key").and_then(|k| k.as_str()) == Some(key) {
                return Some(
                    v.get("states")
                        .and_then(|s| s.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                );
            }
            if let Some(children) = v.get("children").and_then(|c| c.as_array()) {
                for child in children {
                    if let Some(found) = find_states(child, key) {
                        return Some(found);
                    }
                }
            }
            None
        }
        find_states(&a11y, key).unwrap_or_default()
    };
    assert!(!harness.app.key("src-refresh-local-paused").focusable);
    assert!(!harness.app.key("src-refresh-srv-paused").focusable);
    assert!(harness.app.key("src-refresh-srv-fail").focusable);
    assert!(node_states("src-refresh-local-paused").contains(&"disabled".into()));
    assert!(node_states("src-refresh-srv-paused").contains(&"disabled".into()));
    assert!(!node_states("src-refresh-srv-fail").contains(&"disabled".into()));
    // Pressing the disabled paused refresh button is a no-op and preserves the index.
    harness.app.tap_key("src-refresh-srv-paused");
    harness.app.settle();
    assert_eq!(harness.app.state().source_books["srv-paused"].len(), 1);
    harness.app.key("source-error-srv-fail");

    // Release slow server -> refresh completes cleanly once.
    slow.release();
    harness.wait_until(|s| s.active_refresh_count() == 0);
    assert_ne!(
        harness.app.state().refresh.phase(),
        PullToRefreshPhase::Refreshing,
        "spinner must stop after the last participating source finishes"
    );
    assert_eq!(
        harness.app.state().source_statuses.get("srv-slow"),
        Some(&SourceStatus::Ready { count: 1 })
    );
    assert!(harness.app.state().book("srv-slow:slow-1").is_some());

    // Refresh when all sources are paused completes immediately.
    harness.app.runtime_mut().update(|s, tx| {
        for l in &mut s.local_sources {
            l.enabled = false;
        }
        for srv in &mut s.server_sources {
            srv.enabled = false;
        }
        s.refresh_all_sources(tx);
    });
    assert_ne!(
        harness.app.state().refresh.phase(),
        PullToRefreshPhase::Refreshing
    );
}

#[test]
fn partial_offline_catalog_explains_counts_on_home_and_library_and_reconnects_once() {
    let dl_dir = TempDir::new("partial-dl");
    let store = Store::at(&dl_dir.0);

    // Prepare 54 server books: first 6 share titles/authors with 6 local books so merged online = 54.
    let mut owned_strings: Vec<(String, String, String)> = Vec::with_capacity(54);
    for i in 1..=54 {
        let title = if i <= 6 {
            format!("Shared Twin Book {i}")
        } else {
            format!("Server Only Book {i:02}")
        };
        let author = if i <= 6 {
            format!("Twin Author {i}")
        } else {
            "Server Author".to_owned()
        };
        owned_strings.push((format!("b{i}"), title, author));
    }
    let refs: Vec<(&str, &str, &str)> = owned_strings
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();
    let mock = MockServer::start(abs_items_json(&refs), None, false);

    let mut state = State::default();
    state.onboarding.open = false;
    state.downloads = Downloads::new(store.clone());
    state.player.files = store.clone();
    state.network_status = offline_status();

    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "Local Folder".into(),
        path: "/sdcard/Audiobooks".into(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    let mut local_books = Vec::new();
    for i in 1..=6 {
        local_books.push(make_book(
            &format!("local-{i}"),
            "local-1",
            SourceKind::Local,
            &format!("Shared Twin Book {i}"),
            &format!("Twin Author {i}"),
        ));
    }
    state.source_books.insert("local-1".into(), local_books);
    state
        .source_statuses
        .insert("local-1".into(), SourceStatus::Ready { count: 6 });

    state
        .server_sources
        .push(make_server_cfg("srv-1", "Home ABS", &mock.base_url, true));
    state
        .server_sessions
        .insert("srv-1".into(), make_session(&mock.base_url));
    state.server_catalog_counts.insert("srv-1".into(), 54);
    state.last_online_catalog_count = Some(54);
    state.stale_server_sources.insert("srv-1".into());

    // 2 downloaded server books (non-twins) -> 6 local + 2 downloaded = 8 visible offline.
    let dl1 = make_book(
        "srv-1:b7",
        "srv-1",
        SourceKind::Server,
        "Server Only Book 07",
        "Server Author",
    );
    let dl2 = make_book(
        "srv-1:b8",
        "srv-1",
        SourceKind::Server,
        "Server Only Book 08",
        "Server Author",
    );
    pin_complete_book(&store, &dl1);
    pin_complete_book(&store, &dl2);
    state.source_books.insert("srv-1".into(), vec![dl1, dl2]);
    state.rebuild_merged_catalog();
    assert_eq!(state.books.len(), 8);

    let mut harness = AppHarness::new(state, (390.0, 844.0));

    // Home shows Offline pill + partial count banner (8 of 54).
    harness.app.key("offline-pill");
    let home_banner = harness.app.key("home-catalog-status");
    assert!(
        home_banner
            .label
            .as_deref()
            .is_some_and(|l| l.contains("8 of 54")
                && l.contains("6 local")
                && l.contains("2 downloaded")),
        "unexpected home banner: {:?}",
        home_banner.label
    );
    harness.app.assert_a11y_guidelines();

    // Library -> Listen shows Offline pill + partial count banner.
    harness.app.tap_key("Library");
    harness.app.settle();
    harness.app.key("offline-pill");
    let lib_banner = harness.app.key("library-catalog-status");
    assert!(
        lib_banner
            .label
            .as_deref()
            .is_some_and(|l| l.contains("8 of 54")),
        "unexpected library listen banner: {:?}",
        lib_banner.label
    );
    harness.app.assert_a11y_guidelines();

    // Library -> Audiobooks shows partial count in action strip + banner.
    harness.app.tap_key("subtab-Audiobooks");
    harness.app.settle();
    harness.app.key("library-catalog-status");
    assert_eq!(
        harness.app.key("library-count").label.as_deref(),
        Some("8 of 54 Titles")
    );
    harness.app.assert_a11y_guidelines();

    // Reconnect WITHOUT pulling -> restores all 54 titles with a single catalog fetch.
    harness
        .app
        .runtime_mut()
        .update(|s, tx| assert!(s.apply_network_status(wifi_online(), tx)));
    harness.wait_until(|s| s.books.len() == 54 && s.active_refresh_count() == 0);
    assert_eq!(mock.items_fetch_count(), 1);
    assert!(harness.app.find_key("offline-pill").is_none());
    assert!(harness.app.find_key("library-catalog-status").is_none());
    assert_eq!(
        harness.app.key("library-count").label.as_deref(),
        Some("54 Titles")
    );
    // Good local rows stayed intact and became the canonical local copies for the 6 twins.
    assert!(harness.app.state().book("local-1").is_some());
    assert_eq!(harness.app.state().server_copies.len(), 6);

    harness.app.tap_key("Home");
    harness.app.settle();
    assert!(harness.app.find_key("offline-pill").is_none());
    assert!(harness.app.find_key("home-catalog-status").is_none());

    harness.app.runtime_mut().update(|s, tx| {
        assert!(!s.apply_network_status(wifi_online(), tx));
        assert!(s.apply_network_status(cellular_online(), tx));
        assert!(s.apply_network_status(wifi_online(), tx));
        if let Some(event_gen) = s.current_event_generation("srv-1") {
            // Duplicate Connected notices after reconnect must not trigger another catalog refresh.
            let _ = s.handle_event_notice("srv-1", event_gen, EventNotice::Connected, tx);
            let _ = s.handle_event_notice("srv-1", event_gen, EventNotice::Connected, tx);
        }
    });
    harness.wait_until(|s| s.active_refresh_count() == 0);
    assert_eq!(mock.items_fetch_count(), 1);
    assert_eq!(harness.app.state().event_reconciles_count(), 0);

    // Delivering new live server events + duplicate events updates once without re-fetching catalog.
    let item55 = EventItem {
        library_id: Some("lib-1".into()),
        media_type: Some("book".into()),
        is_missing: false,
        is_invalid: false,
        book: make_book(
            "b55",
            "",
            SourceKind::Server,
            "Brand New Title 55",
            "Server Author",
        ),
        progress: None,
    };
    harness.app.runtime_mut().update(|s, tx| {
        assert!(s.apply_server_event("srv-1", ServerEvent::ItemsAdded(vec![item55.clone()]), tx));
        assert!(!s.apply_server_event("srv-1", ServerEvent::ItemsAdded(vec![item55]), tx));
        let prog = RemoteProgress {
            library_item_id: "b55".into(),
            current_time: 120.0,
            duration: 1800.0,
            is_finished: false,
            last_update: 5_000,
            device_name: Some("Browser".into()),
        };
        assert!(s.apply_server_event(
            "srv-1",
            ServerEvent::ProgressUpdated(vec![prog.clone()]),
            tx
        ));
        assert!(!s.apply_server_event("srv-1", ServerEvent::ProgressUpdated(vec![prog]), tx));
    });
    harness.app.settle();
    assert_eq!(harness.app.state().books.len(), 55);
    assert_eq!(
        harness.app.state().book("srv-1:b55").unwrap().position,
        120.0
    );
    assert_eq!(mock.items_fetch_count(), 1);

    // A second offline -> online transition refreshes once more (total 2), even if Connected
    // arrives immediately while the reconnect refresh is in flight or after it settles.
    harness.app.runtime_mut().update(|s, tx| {
        assert!(s.apply_network_status(offline_status(), tx));
        assert!(s.apply_network_status(wifi_online(), tx));
        if let Some(event_gen) = s.current_event_generation("srv-1") {
            let _ = s.handle_event_notice("srv-1", event_gen, EventNotice::Connected, tx);
        }
    });
    harness.wait_until(|s| s.active_refresh_count() == 0);
    harness.app.runtime_mut().update(|s, tx| {
        if let Some(event_gen) = s.current_event_generation("srv-1") {
            let _ = s.handle_event_notice("srv-1", event_gen, EventNotice::Connected, tx);
        }
    });
    assert_eq!(mock.items_fetch_count(), 2);
}

#[test]
fn home_and_library_distinguish_loading_offline_error_paused_reconnect_and_empty_states() {
    let mut state = State::default();
    state.onboarding.open = false;
    state.network_status = wifi_online();
    state.server_sources.push(make_server_cfg(
        "srv-1",
        "Home ABS",
        "http://127.0.0.1:1",
        true,
    ));
    state
        .server_sessions
        .insert("srv-1".into(), make_session("http://127.0.0.1:1"));
    state
        .source_statuses
        .insert("srv-1".into(), SourceStatus::Loading);
    // Even with a filter active, an empty catalog reports the catalog state instead of "Clear all filters".
    state.filter = BookFilter::InProgress;

    let mut app = TestApp::phone(state, spec().view);
    app.settle();

    // 1. Loading state on Home and Library.
    app.find_text("Loading your library…")
        .expect("Home loading state");
    assert!(app.find_text("No audiobooks yet").is_none());
    app.tap_key("Library");
    app.settle();
    app.tap_key("subtab-Audiobooks");
    app.settle();
    app.find_text("Loading your library…")
        .expect("Library loading state");
    assert!(
        app.find_key("filter-clear-all").is_none()
            || app.find_text("No titles match these filters").is_none()
    );

    // 2. Offline with 0 local/downloaded books.
    app.runtime_mut().update(|s, _| {
        s.network_status = offline_status();
        s.source_statuses.insert("srv-1".into(), SourceStatus::Idle);
    });
    app.settle();
    app.find_text("Offline · No titles on this device")
        .expect("Library offline empty state");
    app.tap_key("Home");
    app.settle();
    app.find_text("Offline · No titles on this device")
        .expect("Home offline empty state");

    // 3. Long error message: readable on Home, Library, and wraps cleanly on Settings.
    let long_err = "Could not connect to https://audiobooks.very-long-internal-homelab-domain.example.com:13378/api/libraries: upstream HTTP 503 Service Unavailable after 30000ms";
    app.runtime_mut().update(|s, _| {
        s.network_status = wifi_online();
        s.source_statuses
            .insert("srv-1".into(), SourceStatus::Error(long_err.into()));
    });
    app.settle();
    app.find_text("Could not load Home ABS")
        .expect("Home error title");
    app.key("home-empty-state-retry");
    app.assert_a11y_guidelines();

    app.tap_key("Library");
    app.settle();
    app.find_text("Could not load Home ABS")
        .expect("Library error title");
    app.key("library-empty-state-retry");
    app.assert_a11y_guidelines();

    app.tap_key("Profile");
    app.settle();
    app.find_text("Sync failed")
        .expect("concise source error badge");
    let err_rect = app.key("source-error-srv-1").rect;
    assert!(
        err_rect[3] >= 36.0 && err_rect[0] + err_rect[2] <= 390.0 + 0.5,
        "long error did not wrap cleanly inside viewport: {err_rect:?}"
    );
    app.find_text("Retry")
        .expect("Settings retry label on errored source");
    app.assert_a11y_guidelines();

    // Narrow 320px viewport check for long error wrapping.
    app.runtime_mut().set_viewport((320.0, 640.0), 2.0);
    app.settle();
    let narrow_err = app.key("source-error-srv-1").rect;
    assert!(
        narrow_err[0] + narrow_err[2] <= 320.0 + 0.5,
        "long error overflowed 320px viewport: {narrow_err:?}"
    );
    app.runtime_mut().set_viewport((390.0, 844.0), 2.0);
    app.settle();
    // 4. Sign-in required (missing session).
    app.runtime_mut().update(|s, _| {
        s.server_sessions.remove("srv-1");
    });
    app.settle();
    app.tap_key("Home");
    app.settle();
    app.find_text("Sign in to Home ABS")
        .expect("Home reconnect state");
    app.find_text("Sign in again")
        .expect("Home reconnect action");

    // 5. All sources paused.
    app.runtime_mut().update(|s, _| {
        s.server_sources[0].enabled = false;
    });
    app.settle();
    app.find_text("All library sources are paused")
        .expect("Home paused state");
    app.find_text("Manage sources")
        .expect("Manage sources action");

    // 6. Genuinely empty online account (Ready { count: 0 }).
    app.runtime_mut().update(|s, _| {
        s.server_sources[0].enabled = true;
        s.server_sessions
            .insert("srv-1".into(), make_session("http://127.0.0.1:1"));
        s.source_statuses
            .insert("srv-1".into(), SourceStatus::Ready { count: 0 });
    });
    app.settle();
    app.find_text("No audiobooks yet")
        .expect("genuinely empty online account");
    app.key("home-empty-state-refresh");

    // 7. German localization check on offline empty state.
    app.runtime_mut().update(|s, _| {
        s.set_language(LanguageMode::German);
        s.network_status = offline_status();
    });
    app.settle();
    app.find_text("Offline · Keine Titel auf diesem Gerät")
        .expect("German offline empty state");
    app.assert_a11y_guidelines();
    app.runtime_mut()
        .update(|s, _| s.set_language(LanguageMode::English));
}
