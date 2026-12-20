use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use hobel::test::TestApp;

use super::*;
use crate::api::Client;
use crate::model::demo_books;
use crate::sources::ServerSourceConfig;

#[derive(Clone, Debug)]
struct RecordedRequest {
    method: String,
    path: String,
    body: String,
}

struct MockAbs {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    responses: Arc<Mutex<VecDeque<(u16, String)>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl MockAbs {
    fn start(responses: Vec<(u16, &str)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock abs");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::new(Mutex::new(
            responses
                .into_iter()
                .map(|(code, body)| (code, body.to_owned()))
                .collect::<VecDeque<_>>(),
        ));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reqs_bg = requests.clone();
        let queue_bg = queue.clone();
        let stop_bg = stop.clone();
        std::thread::spawn(move || {
            while !stop_bg.load(std::sync::atomic::Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 8192];
                        let mut raw = Vec::new();
                        let mut expected_len = None;
                        let mut header_end = None;
                        loop {
                            let n = stream.read(&mut buf).unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            raw.extend_from_slice(&buf[..n]);
                            if header_end.is_none()
                                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&raw[..pos]);
                                for line in headers.lines() {
                                    if let Some((k, v)) = line.split_once(':')
                                        && k.eq_ignore_ascii_case("content-length")
                                    {
                                        expected_len = v.trim().parse::<usize>().ok();
                                    }
                                }
                            }
                            if let Some(hend) = header_end {
                                let need = expected_len.unwrap_or(0);
                                if raw.len() >= hend + need {
                                    break;
                                }
                            }
                        }
                        let hend = header_end.unwrap_or(raw.len());
                        let head = String::from_utf8_lossy(&raw[..hend]);
                        let first_line = head.lines().next().unwrap_or("");
                        let mut parts = first_line.split_whitespace();
                        let method = parts.next().unwrap_or("").to_owned();
                        let path = parts.next().unwrap_or("").to_owned();
                        // This mock serves the REST API only. Never consume a session reply for Engine.IO.
                        if path.starts_with("/socket.io/?") && method == "GET" {
                            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                            continue;
                        }
                        let body = String::from_utf8_lossy(&raw[hend..]).into_owned();
                        reqs_bg
                            .lock()
                            .unwrap()
                            .push(RecordedRequest { method, path, body });
                        let (status, resp_body) = queue_bg
                            .lock()
                            .unwrap()
                            .pop_front()
                            .unwrap_or((200, "OK".to_owned()));
                        let reply = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                            resp_body.len()
                        );
                        let _ = stream.write_all(reply.as_bytes());
                        let _ = stream.flush();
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
            requests,
            responses: queue,
            stop,
        }
    }

    fn take_requests(&self) -> Vec<RecordedRequest> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }

    fn push_response(&self, status: u16, body: &str) {
        self.responses
            .lock()
            .unwrap()
            .push_back((status, body.to_owned()));
    }
}

impl Drop for MockAbs {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn server_book(source_id: &str, remote_id: &str) -> Book {
    let mut book = demo_books().remove(0);
    book.id = format!("{source_id}:{remote_id}");
    book.source_id = source_id.into();
    book.source_kind = SourceKind::Server;
    book.remote_id = Some(remote_id.into());
    book.position = 0.0;
    book.finished = false;
    book
}

fn configured_state(server_url: &str) -> (State, Book) {
    let mut state = State::default();
    state.onboarding.open = false;
    state.network_status.online = true;
    let book = server_book("srv-1", "item-1");
    state.server_sources.push(ServerSourceConfig {
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        media_type: "book".into(),
        id: "srv-1".into(),
        name: "ABS".into(),
        server: server_url.into(),
        username: "listener".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Audiobooks".into()),
        enabled: true,
    });
    state.server_sessions.insert(
        "srv-1".into(),
        crate::model::AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server: server_url.into(),
            username: "listener".into(),
            token: "tok-secret".into(),
        },
    );
    state
        .source_books
        .insert("srv-1".into(), vec![book.clone()]);
    state.rebuild_merged_catalog();
    (state, book)
}

struct Harness {
    app: TestApp<State>,
    rx: std::sync::mpsc::Receiver<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>,
}

impl Harness {
    fn drain(&mut self) {
        while let Ok(cb) = self.rx.try_recv() {
            self.app.runtime_mut().update(|s, tx| cb(s, tx));
        }
        self.app.settle();
    }

    fn settle_requests(&mut self, mock: &MockAbs, expected: usize) -> Vec<RecordedRequest> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            self.drain();
            if mock.requests.lock().unwrap().len() >= expected
                && self.app.state().sessions.busy.is_empty()
                && self.app.state().progress.busy.is_empty()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.drain();
        mock.take_requests()
    }
}
fn run_app(mut state: State) -> Harness {
    let (tx, rx) = std::sync::mpsc::channel();
    state.storage.test_ui = Some(tx);
    let cell = Mutex::new(Some(state));
    let app_builder = hobel::App::new(crate::spec());
    let handle = app_builder.handle();
    let app_builder = app_builder.init(move || {
        let mut s = cell.lock().unwrap().take().expect("state");
        s.handle = Some(handle.clone());
        s
    });
    let mut app = TestApp::from_app(app_builder);
    app.settle();
    Harness { app, rx }
}

#[test]
fn pseudonymous_device_identity_persists_across_restarts_and_upgrades() {
    let dir = std::env::temp_dir().join(format!("oa-sessions-id-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prefs_path = dir.join("prefs.json");

    let mut first = State::default();
    first.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    let info = first.device_info();
    assert!(!info.device_id.is_empty());
    assert_eq!(info.client_name, "OpenAudible");
    assert!(!info.client_version.is_empty());
    assert!(info.device_name.starts_with("OpenAudible "));
    first.on_close();

    let prefs = hobel::prefs::Prefs::at(&prefs_path);
    let loaded_settings: super::super::storage::Settings = prefs.get("settings").unwrap();
    let mut second = State::default();
    second.apply_saved_sessions(loaded_settings.sessions);
    assert_eq!(second.device_info().device_id, info.device_id);

    // Upgrade from a legacy 0.1.15 profile with an empty device_id allocates a fresh UUID v4.
    let mut upgraded = State::default();
    upgraded.apply_saved_sessions(SavedSessions::default());
    assert!(!upgraded.device_info().device_id.is_empty());
    assert_ne!(upgraded.device_info().device_id, info.device_id);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn playback_controller_measures_rate_pause_and_seeks_accurately() {
    let mut state = State::default();
    state.use_demo();
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.play(tx.clock());
    });
    let start_pos = h.app.state().player.position();
    let initial = h.app.state().stats.total_millis;
    h.app.advance(4.0);
    assert!((h.app.state().player.position() - (start_pos + 4.0)).abs() < 0.01);

    h.app.runtime_mut().update(|s, tx| {
        s.player.set_rate(2.0);
        s.playback_changed(tx);
    });
    h.app.advance(3.0);
    assert!((h.app.state().player.position() - (start_pos + 10.0)).abs() < 0.01);

    h.app.runtime_mut().update(|s, tx| {
        s.player.seek(start_pos + 110.0);
        s.playback_changed(tx);
    });
    h.app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    h.app.advance(5.0);
    h.app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    h.app.advance(2.0);
    let total = (h.app.state().stats.total_millis - initial) as f64 / 1000.0;
    assert!(
        (total - 9.0).abs() < 0.1,
        "expected ~9.0s wall-clock listening (4 + 3 + 2), got {total}"
    );
}

#[test]
fn live_session_syncs_measured_deltas_closes_on_switch_and_falls_back_on_404() {
    let mock = MockAbs::start(vec![(200, "OK"), (404, "Not Found"), (200, "OK")]);
    let (state, book) = configured_state(&mock.base_url);
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), true);
        s.start_listening_session(&book, Some("sess-live-1".into()), 0.0, tx.clock());
    });
    h.app.advance(16.0);

    let reqs = h.settle_requests(&mock, 1);
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/api/session/sess-live-1/sync");
    let body: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    let time_listened = body["timeListened"].as_f64().unwrap();
    assert!(
        (time_listened - 15.0).abs() <= 2.0,
        "expected ~15-16s delta, got {time_listened}"
    );

    h.app.advance(4.0);
    let other = server_book("srv-1", "item-2");
    h.app.runtime_mut().update(move |s, tx| {
        s.start_listening_session(&other, Some("sess-live-2".into()), 0.0, tx.clock());
    });
    let reqs: Vec<_> = h
        .settle_requests(&mock, 2)
        .into_iter()
        .filter(|r| r.path.starts_with("/api/session/"))
        .collect();
    assert_eq!(
        reqs.len(),
        2,
        "expected /close then /session/local: {reqs:?}"
    );
    assert_eq!(reqs[0].path, "/api/session/sess-live-1/close");
    assert_eq!(reqs[1].path, "/api/session/local");
    let local: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(local["id"], "sess-live-1");
    assert_eq!(local["libraryItemId"], "item-1");
    let total_listening = local["timeListening"].as_f64().unwrap();
    assert!(
        (total_listening - 20.0).abs() <= 1.0,
        "expected ~20s cumulative timeListening, got {total_listening}"
    );
}

#[test]
fn paused_live_session_still_checks_the_server_and_resumes() {
    let mock = MockAbs::start(vec![(200, r#"{"currentTime":0,"isFinished":false}"#)]);
    let (state, book) = configured_state(&mock.base_url);
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), false);
        s.start_listening_session(&book, Some("sess-resume".into()), 0.0, tx.clock());
        s.resume_playback(tx);
    });
    let requests = h.settle_requests(&mock, 1);
    assert!(
        requests
            .iter()
            .any(|r| r.method == "GET" && r.path.contains("/me/progress/item-1")),
        "{requests:?}"
    );
    assert!(h.app.state().player.is_playing());
}

#[test]
fn disabled_sync_drops_pending_work_and_sends_no_progress_or_session_sync() {
    let mock = MockAbs::start(vec![]);
    let (state, book) = configured_state(&mock.base_url);
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.set_progress_sync(false, tx);
        s.player.load_demo(book.clone(), tx.clock(), true);
        s.start_listening_session(&book, None, 0.0, tx.clock());
    });
    h.app.advance(20.0);
    h.app.runtime_mut().update(|s, tx| {
        s.close_active_session(tx.clock());
    });
    h.drain();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        mock.take_requests().is_empty(),
        "disabled sync must send zero requests while disabled"
    );
    h.app
        .runtime_mut()
        .update(|s, tx| s.set_progress_sync(true, tx));
    h.drain();
    std::thread::sleep(std::time::Duration::from_millis(50));
    let after = mock.take_requests();
    assert!(
        after
            .iter()
            .all(|r| r.method == "GET" && r.path.starts_with("/api/me/progress/")),
        "re-enabling sync must not retroactively upload disabled sessions or progress: {after:?}"
    );
}

#[test]
fn offline_session_survives_restart_and_reconciles_once_on_reconnect() {
    let dir = std::env::temp_dir().join(format!("oa-sessions-offline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prefs_path = dir.join("prefs.json");

    let mock = MockAbs::start(vec![(200, "OK")]);
    let (mut state, book) = configured_state(&mock.base_url);
    state.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    state.network_status.online = false;

    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), true);
        s.start_listening_session(&book, None, 10.0, tx.clock());
    });
    h.app.advance(12.0);
    h.app.runtime_mut().update(|s, _| s.on_close());
    assert!(
        mock.take_requests().is_empty(),
        "offline session must not hit network while offline"
    );

    let prefs = hobel::prefs::Prefs::at(&prefs_path);
    let saved_settings: super::super::storage::Settings = prefs.get("settings").unwrap();
    assert_eq!(saved_settings.sessions.pending.len(), 1);
    let saved_session_id = saved_settings.sessions.pending[0].id.clone();

    let (mut restarted, _) = configured_state(&mock.base_url);
    restarted.apply_saved_sessions(saved_settings.sessions);
    let mut h2 = run_app(restarted);
    h2.app.runtime_mut().update(|s, _| {
        s.network_status.online = true;
        s.flush_sessions();
    });

    let reqs = h2.settle_requests(&mock, 1);
    assert_eq!(reqs.len(), 1);
    let local: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert_eq!(local["id"], saved_session_id);
    assert!((local["timeListening"].as_f64().unwrap() - 12.0).abs() < 0.5);
    assert!(h2.app.state().sessions.pending.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_session_sync_backs_off_and_retries_without_spinning() {
    let mock = MockAbs::start(vec![(503, "Unavailable"), (200, "OK")]);
    let (state, book) = configured_state(&mock.base_url);
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), false);
        s.start_listening_session(&book, None, 0.0, tx.clock());
        s.record_session_listening(5.0, tx.clock());
        s.close_active_session(tx.clock());
    });
    let reqs = h.settle_requests(&mock, 1);
    assert_eq!(reqs.len(), 1);

    let retry_due = h.app.state().sessions.failed[&h.app.state().sessions.pending[0].id]
        .expect("503 schedules bounded retry");
    assert!(h.app.state().toast_msg.is_some());

    h.app
        .advance((retry_due - h.app.runtime().clock - 0.5).max(0.0) as f32);
    h.drain();
    assert!(mock.take_requests().is_empty());

    h.app.advance(1.0);
    let reqs = h.settle_requests(&mock, 1);
    assert_eq!(reqs.len(), 1);
    assert!(h.app.state().sessions.pending.is_empty());
    assert!(h.app.state().sessions.failed.is_empty());

    mock.push_response(401, "Unauthorized");
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), false);
        s.start_listening_session(&book, None, 0.0, tx.clock());
        s.record_session_listening(3.0, tx.clock());
        s.close_active_session(tx.clock());
    });
    let _ = h.settle_requests(&mock, 1);
    let pending_id = h.app.state().sessions.pending[0].id.clone();
    assert_eq!(h.app.state().sessions.failed[&pending_id], None);
}

#[test]
fn replay_session_keeps_server_finished_position_intact() {
    let mock = MockAbs::start(vec![(200, "OK")]);
    let (mut state, mut book) = configured_state(&mock.base_url);
    book.finished = true;
    book.position = book.duration;
    state
        .source_books
        .insert("srv-1".into(), vec![book.clone()]);
    state.rebuild_merged_catalog();
    let mut h = run_app(state);
    h.app.runtime_mut().update(|s, tx| {
        s.player.load_demo(book.clone(), tx.clock(), false);
        s.player.seek(30.0);
        s.player.play(tx.clock());
        s.start_listening_session(&book, None, 30.0, tx.clock());
    });
    h.app.advance(5.0);
    h.app
        .runtime_mut()
        .update(|s, tx| s.close_active_session(tx.clock()));
    let reqs = h.settle_requests(&mock, 1);
    assert_eq!(reqs.len(), 1);
    let local: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert!(
        (local["currentTime"].as_f64().unwrap() - book.duration).abs() < 0.01,
        "replay must report completed position instead of 30s so ABS keeps isFinished=true: {local}"
    );
    assert!((local["timeListening"].as_f64().unwrap() - 5.0).abs() < 0.5);
}

#[test]
fn live_abs_sessions_sync_close_and_reconcile_without_double_counting() {
    let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to run live ABS session verification.");
        return;
    };
    let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
        .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
    let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());

    pollster::block_on(async {
        let account = Client::new(&server)
            .unwrap()
            .login(&username, &password)
            .await
            .unwrap();
        let client = Client::authorized(&account.session).unwrap();
        let wanted = std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY").ok();
        let library = client
            .fetch_libraries()
            .await
            .unwrap()
            .into_iter()
            .find(|l| l.media_type == "book" && wanted.as_ref().is_none_or(|n| n == &l.name))
            .unwrap();
        let books = client.fetch_library_items(&library.id).await.unwrap();
        let book = books
            .iter()
            .min_by(|a, b| a.duration.total_cmp(&b.duration))
            .unwrap();

        let dev_a = DeviceInfo::for_device(uuid::Uuid::new_v4().to_string());
        let dev_b = DeviceInfo::for_device(uuid::Uuid::new_v4().to_string());

        // Client A: open -> sync 7.5s -> close with 4.5s -> total 12.0s at pos 14.0.
        let play_a = client
            .start_play_session_for(&book.id, &dev_a)
            .await
            .unwrap();
        client
            .sync_play_session(
                &play_a.id,
                &SessionSyncPayload {
                    current_time: 7.5,
                    time_listened: 7.5,
                    duration: book.duration,
                },
            )
            .await
            .unwrap();
        client
            .close_play_session(
                &play_a.id,
                Some(&SessionSyncPayload {
                    current_time: 14.0,
                    time_listened: 4.5,
                    duration: book.duration,
                }),
            )
            .await
            .unwrap();

        // Client B: open -> close -> sync_local fallback / idempotency check.
        let play_b1 = client
            .start_play_session_for(&book.id, &dev_b)
            .await
            .unwrap();
        client
            .sync_play_session(
                &play_b1.id,
                &SessionSyncPayload {
                    current_time: 3.0,
                    time_listened: 3.0,
                    duration: book.duration,
                },
            )
            .await
            .unwrap();
        // Opening another session on dev_b forces ABS to close play_b1 on the server.
        let play_b2 = client
            .start_play_session_for(&book.id, &dev_b)
            .await
            .unwrap();
        let close_b1 = client
            .close_play_session(
                &play_b1.id,
                Some(&SessionSyncPayload {
                    current_time: 8.0,
                    time_listened: 5.0,
                    duration: book.duration,
                }),
            )
            .await;
        assert_eq!(close_b1, Err(crate::api::status_error(404)));
        client.close_play_session(&play_b2.id, None).await.unwrap();

        // Fallback via /api/session/local updates play_b1 idempotently (no duplicate row, total 8.0s).
        let now = crate::model::now_ms();
        let local_b1 = LocalSessionPayload {
            id: play_b1.id.clone(),
            library_item_id: book.id.clone(),
            episode_id: None,
            media_type: "book",
            duration: book.duration,
            play_method: PLAY_METHOD_DIRECT_PLAY,
            media_player: "openaudible",
            device_info: dev_b.clone(),
            start_time: 0.0,
            current_time: 8.0,
            time_listening: 8.0,
            started_at: now - 8_000,
            updated_at: now,
        };
        client.sync_local_session(&local_b1).await.unwrap();
        // Re-sending the exact same local session does not double-count.
        client.sync_local_session(&local_b1).await.unwrap();

        let sessions = client
            .fetch_item_listening_sessions(&book.id)
            .await
            .unwrap();
        let rec_a = sessions
            .iter()
            .find(|s| s.id == play_a.id)
            .expect("session A saved");
        assert!((rec_a.time_listening - 12.0).abs() < 0.01, "{rec_a:?}");
        assert!((rec_a.current_time - 14.0).abs() < 0.01, "{rec_a:?}");
        assert!(rec_a.started_at > 0 && rec_a.updated_at >= rec_a.started_at);
        assert_eq!(
            rec_a
                .device_info
                .as_ref()
                .and_then(|d| d.device_id.as_deref()),
            Some(dev_a.device_id.as_str())
        );
        assert_eq!(
            rec_a
                .device_info
                .as_ref()
                .and_then(|d| d.client_name.as_deref()),
            Some("OpenAudible")
        );
        assert_eq!(
            rec_a
                .device_info
                .as_ref()
                .and_then(|d| d.device_name.as_deref()),
            Some(dev_a.device_name.as_str())
        );

        let b1_matches: Vec<_> = sessions.iter().filter(|s| s.id == play_b1.id).collect();
        assert_eq!(b1_matches.len(), 1, "no duplicate sessions for play_b1");
        assert!((b1_matches[0].time_listening - 8.0).abs() < 0.01);
        assert!(
            !sessions.iter().any(|s| s.id == play_b2.id),
            "0s session not saved"
        );
    });
}
