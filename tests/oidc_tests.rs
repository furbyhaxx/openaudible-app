use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use base64::Engine;
use hobel::test::TestApp;
use open_audible::api::oidc::{LoopbackListener, LoopbackWaitError, pkce_challenge};
use open_audible::api::{Client, OidcStartError};
use open_audible::model::AppTab;
use open_audible::sources::{ServerAuthKind, SourceStatus};
use open_audible::state::download_manager::DownloadStatus;
use open_audible::{State, spec};
use serde_json::json;
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone)]
struct MockConfig {
    auth_methods: Vec<String>,
    oidc_button_text: Option<String>,
    reject_redirect_prefix: Option<String>,
    omit_oidc_cookie: bool,
    unsafe_location: Option<String>,
    require_pkce_match: bool,
    revoked: bool,
    user_type: String,
    can_download: bool,
    username: String,
    password: String,
    api_key: String,
}

impl Default for MockConfig {
    fn default() -> Self {
        Self {
            auth_methods: vec!["local".into(), "openid".into()],
            oidc_button_text: Some("Login with Pocket ID".into()),
            reject_redirect_prefix: None,
            omit_oidc_cookie: false,
            unsafe_location: None,
            require_pkce_match: true,
            revoked: false,
            user_type: "user".into(),
            can_download: true,
            username: "alice".into(),
            password: "secret-password".into(),
            api_key: "abs_scoped_key_123".into(),
        }
    }
}

struct MockAbs {
    base_url: String,
    stop: Arc<AtomicBool>,
    cfg: Arc<Mutex<MockConfig>>,
    requests: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl MockAbs {
    fn start(cfg: MockConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{port}");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let cfg = Arc::new(Mutex::new(cfg));
        let cfg_bg = Arc::clone(&cfg);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_bg = Arc::clone(&requests);
        let pending_pkce = Arc::new(Mutex::new(HashMap::<String, String>::new()));

        let thread = thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        handle_mock_conn(stream, &cfg_bg, &requests_bg, &pending_pkce);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url,
            stop,
            cfg,
            requests,
            thread: Some(thread),
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockAbs {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.base_url.trim_start_matches("http://"));
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn read_http_request(
    stream: &mut TcpStream,
) -> Option<(String, String, HashMap<String, String>, String)> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        match stream.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            }
            Err(_) => return None,
        }
    };
    let head = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut first_parts = first.split_whitespace();
    let method = first_parts.next()?.to_owned();
    let target = first_parts.next()?.to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    while buf.len() < header_end + content_len {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = String::from_utf8_lossy(&buf[header_end..buf.len().min(header_end + content_len)])
        .into_owned();
    Some((method, target, headers, body))
}

fn write_http(stream: &mut TcpStream, status: &str, extra_headers: &[(&str, &str)], body: &str) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn user_json(
    cfg: &MockConfig,
    access_token: &str,
    refresh_token: Option<&str>,
    legacy_token: &str,
) -> serde_json::Value {
    json!({
        "user": {
            "username": cfg.username,
            "type": cfg.user_type,
            "isActive": true,
            "isLocked": false,
            "token": legacy_token,
            "accessToken": access_token,
            "refreshToken": refresh_token,
            "permissions": {
                "download": cfg.can_download,
                "update": cfg.user_type != "guest",
                "delete": false,
                "upload": false,
                "accessAllLibraries": true,
                "accessExplicitContent": true
            },
            "mediaProgress": [],
            "bookmarks": []
        }
    })
}

fn handle_mock_conn(
    mut stream: TcpStream,
    cfg_lock: &Arc<Mutex<MockConfig>>,
    requests: &Arc<Mutex<Vec<String>>>,
    pending_pkce: &Arc<Mutex<HashMap<String, String>>>,
) {
    let Some((method, target, headers, body)) = read_http_request(&mut stream) else {
        return;
    };
    let cfg = cfg_lock.lock().unwrap().clone();
    let parsed = Url::parse(&format!("http://127.0.0.1{target}")).unwrap();
    let path = parsed.path().to_owned();
    requests.lock().unwrap().push(format!("{method} {path}"));
    let query: HashMap<String, String> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    match (method.as_str(), path.as_str()) {
        ("GET", "/status") => {
            let body = json!({
                "app": "audiobookshelf",
                "serverVersion": "2.19.0",
                "isInit": true,
                "authMethods": cfg.auth_methods,
                "authFormData": {
                    "authOpenIDButtonText": cfg.oidc_button_text,
                }
            })
            .to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        ("GET", "/auth/openid") => {
            if !cfg.auth_methods.iter().any(|m| m == "openid") {
                write_http(&mut stream, "404 Not Found", &[], "disabled");
                return;
            }
            let redirect_uri = query.get("redirect_uri").cloned().unwrap_or_default();
            if let Some(prefix) = &cfg.reject_redirect_prefix
                && redirect_uri.starts_with(prefix)
            {
                write_http(&mut stream, "400 Bad Request", &[], "Invalid redirect_uri");
                return;
            }
            if let (Some(state), Some(challenge)) =
                (query.get("state"), query.get("code_challenge"))
            {
                pending_pkce
                    .lock()
                    .unwrap()
                    .insert(state.clone(), challenge.clone());
            }
            let location = cfg.unsafe_location.clone().unwrap_or_else(|| {
                format!(
                    "https://idp.example.test/authorize?state={}&redirect_uri={}",
                    query.get("state").cloned().unwrap_or_default(),
                    urlencoding_simple(&redirect_uri),
                )
            });
            if cfg.omit_oidc_cookie {
                write_http(&mut stream, "302 Found", &[("Location", &location)], "");
            } else {
                write_http(
                    &mut stream,
                    "302 Found",
                    &[
                        ("Location", &location),
                        ("Set-Cookie", "abs_oidc=sess-cookie-42; Path=/; HttpOnly"),
                    ],
                    "",
                );
            }
        }
        ("GET", "/auth/openid/callback") => {
            let cookie_ok = headers
                .get("cookie")
                .is_some_and(|c| c.contains("abs_oidc=sess-cookie-42"));
            let state = query.get("state").cloned().unwrap_or_default();
            let verifier = query.get("code_verifier").cloned().unwrap_or_default();
            let code = query.get("code").cloned().unwrap_or_default();
            let expected_challenge = pending_pkce.lock().unwrap().get(&state).cloned();
            let pkce_ok = !cfg.require_pkce_match
                || expected_challenge.is_some_and(|cc| {
                    cc == base64::engine::general_purpose::URL_SAFE_NO_PAD
                        .encode(Sha256::digest(verifier.as_bytes()))
                });
            if !cookie_ok || !pkce_ok || code != "auth-code-ok" {
                write_http(&mut stream, "401 Unauthorized", &[], "bad callback");
                return;
            }
            let body = user_json(
                &cfg,
                "oidc-access-1",
                Some("oidc-refresh-1"),
                "legacy-token",
            )
            .to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        ("POST", "/auth/refresh") => {
            let refresh = headers.get("x-refresh-token").map(String::as_str);
            if cfg.revoked || refresh != Some("oidc-refresh-1") {
                write_http(&mut stream, "401 Unauthorized", &[], "expired");
                return;
            }
            let body = user_json(
                &cfg,
                "oidc-access-2",
                Some("oidc-refresh-2"),
                "legacy-token",
            )
            .to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        ("POST", "/login") => {
            let parsed_body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            if parsed_body["username"] == cfg.username && parsed_body["password"] == cfg.password {
                let body = user_json(&cfg, "", None, "password-jwt-1").to_string();
                write_http(
                    &mut stream,
                    "200 OK",
                    &[("Content-Type", "application/json")],
                    &body,
                );
            } else {
                write_http(&mut stream, "401 Unauthorized", &[], "bad password");
            }
        }
        ("POST", "/api/authorize") => {
            let auth = headers.get("authorization").map(String::as_str);
            let valid = !cfg.revoked
                && matches!(
                    auth,
                    Some(h) if h == format!("Bearer {}", cfg.api_key)
                        || h == "Bearer oidc-access-1"
                        || h == "Bearer oidc-access-2"
                        || h == "Bearer password-jwt-1"
                );
            if !valid {
                write_http(&mut stream, "401 Unauthorized", &[], "unauthorized");
                return;
            }
            let tok = auth.unwrap().trim_start_matches("Bearer ");
            let body = user_json(&cfg, tok, None, tok).to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        ("GET", "/api/libraries") => {
            if cfg.revoked {
                write_http(&mut stream, "401 Unauthorized", &[], "unauthorized");
                return;
            }
            let body = json!({
                "libraries": [{ "id": "lib-books", "name": "OIDC Library", "mediaType": "book" }]
            })
            .to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        ("GET", "/api/libraries/lib-books/items") => {
            if cfg.revoked {
                write_http(&mut stream, "401 Unauthorized", &[], "unauthorized");
                return;
            }
            let body = json!({
                "total": 1,
                "results": [{
                    "id": "item-1",
                    "media": {
                        "duration": 1800.0,
                        "metadata": {
                            "title": "OIDC Book One",
                            "authorName": "Test Author",
                            "narratorName": "Test Narrator",
                            "genres": ["Fiction"]
                        },
                        "numTracks": 1,
                        "numAudioFiles": 1,
                        "numChapters": 1
                    }
                }]
            })
            .to_string();
            write_http(
                &mut stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &body,
            );
        }
        _ => write_http(&mut stream, "404 Not Found", &[], "not found"),
    }
}

fn urlencoding_simple(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn drive_ui(init: impl FnOnce(&mut State) + 'static) -> TestApp<State> {
    let mut state = State::default();
    init(&mut state);
    let mut test_app = TestApp::phone(state, spec().view);
    test_app.settle();
    test_app
}

#[test]
fn loopback_listener_handles_favicon_non_get_callback_cancel_and_timeout() {
    let listener = LoopbackListener::bind().unwrap();
    let port = listener.port();
    let handle = thread::spawn(move || listener.wait(Duration::from_secs(3)));

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let fav = agent
        .get(&format!("http://127.0.0.1:{port}/favicon.ico"))
        .call()
        .unwrap();
    assert_eq!(fav.status().as_u16(), 404);

    let post = agent
        .post(&format!("http://127.0.0.1:{port}/oauth/callback"))
        .send("")
        .unwrap();
    assert_eq!(post.status().as_u16(), 405);

    let cb = agent
        .get(&format!(
            "http://127.0.0.1:{port}/oauth/callback?code=auth-code-ok&state=st-1"
        ))
        .call()
        .unwrap();
    assert_eq!(cb.status().as_u16(), 200);
    let url = handle.join().unwrap().unwrap();
    assert_eq!(
        url,
        format!("http://127.0.0.1:{port}/oauth/callback?code=auth-code-ok&state=st-1")
    );

    let err_listener = LoopbackListener::bind().unwrap();
    let err_port = err_listener.port();
    let err_handle = thread::spawn(move || err_listener.wait(Duration::from_secs(3)));
    let err_cb = agent
        .get(&format!(
            "http://127.0.0.1:{err_port}/oauth/callback?error=access_denied&state=st-2"
        ))
        .call()
        .unwrap();
    assert_eq!(err_cb.status().as_u16(), 400);
    assert_eq!(
        err_handle.join().unwrap().unwrap(),
        format!("http://127.0.0.1:{err_port}/oauth/callback?error=access_denied&state=st-2")
    );

    let listener = LoopbackListener::bind().unwrap();
    let cancel = listener.cancel_handle();
    let cancelled = thread::spawn(move || listener.wait(Duration::from_secs(3)));
    cancel.store(true, Ordering::Release);
    assert_eq!(cancelled.join().unwrap(), Err(LoopbackWaitError::Cancelled));

    let listener = LoopbackListener::bind().unwrap();
    assert_eq!(
        listener.wait(Duration::from_millis(20)),
        Err(LoopbackWaitError::Expired)
    );
}

#[test]
fn client_oidc_pkce_refresh_password_and_scoped_api_key_roundtrips() {
    let mock = MockAbs::start(MockConfig::default());
    let client = Client::new(&mock.base_url).unwrap();

    pollster::block_on(async {
        let status = client.server_status().await.unwrap();
        assert!(status.supports_local());
        assert!(status.supports_oidc());
        assert_eq!(status.oidc_button_label(), Some("Login with Pocket ID"));

        let (auth_url, cookies) = client
            .start_oidc(
                "http://127.0.0.1:12345/oauth/callback",
                "state-a",
                &pkce_challenge("verifier-a"),
            )
            .await
            .unwrap();
        assert!(auth_url.starts_with("https://idp.example.test/authorize"));
        assert!(cookies.contains("abs_oidc=sess-cookie-42"));

        let account = client
            .finish_oidc(&cookies, "auth-code-ok", "state-a", "verifier-a")
            .await
            .unwrap();
        assert_eq!(account.auth_kind, ServerAuthKind::Oidc);
        assert_eq!(account.session.username, "alice");

        let refreshed = Client::authorized(&account.session)
            .unwrap()
            .refresh_session("oidc-refresh-1", ServerAuthKind::Oidc)
            .await
            .unwrap();
        assert_eq!(refreshed.auth_kind, ServerAuthKind::Oidc);

        let pw = client.login("alice", "secret-password").await.unwrap();
        assert_eq!(pw.auth_kind, ServerAuthKind::Password);

        let key = client
            .clone()
            .login_with_key("abs_scoped_key_123".into())
            .await
            .unwrap();
        assert_eq!(key.auth_kind, ServerAuthKind::ApiKey);
    });

    mock.cfg.lock().unwrap().reject_redirect_prefix = Some("http://127.0.0.1".into());
    pollster::block_on(async {
        assert_eq!(
            client
                .start_oidc("http://127.0.0.1:12345/oauth/callback", "s", "c")
                .await
                .unwrap_err(),
            OidcStartError::RejectedRedirectUri
        );
    });

    mock.cfg.lock().unwrap().unsafe_location = Some("javascript:alert(1)".into());
    pollster::block_on(async {
        assert!(matches!(
            client
                .start_oidc("openaudible://oauth", "s", "c")
                .await
                .unwrap_err(),
            OidcStartError::Error(_)
        ));
    });

    mock.cfg.lock().unwrap().unsafe_location = None;
    mock.cfg.lock().unwrap().omit_oidc_cookie = true;
    pollster::block_on(async {
        assert!(matches!(
            client
                .start_oidc("openaudible://oauth", "s", "c")
                .await
                .unwrap_err(),
            OidcStartError::Error(_)
        ));
    });

    mock.cfg.lock().unwrap().revoked = true;
    pollster::block_on(async {
        assert!(
            client
                .clone()
                .login_with_key("abs_scoped_key_123".into())
                .await
                .is_err()
        );
    });
    let seen = mock.requests();
    assert!(seen.iter().any(|r| r == "GET /auth/openid/callback"));
    assert!(seen.iter().any(|r| r == "POST /auth/refresh"));
    assert!(seen.iter().any(|r| r == "POST /api/authorize"));
}

#[test]
fn onboarding_ui_adapts_to_server_auth_methods_and_api_key_toggle() {
    let mock = MockAbs::start(MockConfig::default());
    let client = Client::new(&mock.base_url).unwrap();
    let both_status = pollster::block_on(client.server_status()).unwrap();
    let server = mock.base_url.clone();

    let mut app = drive_ui(move |s| {
        s.open_add_server_wizard(false);
        s.onboarding.server_url.text = server;
        s.onboarding.server_status = Some(both_status);
    });
    assert!(app.find_key("sign-in-oidc").is_some());
    assert!(app.find_key("sign-in").is_some());
    assert!(app.find_key("password").is_some());
    app.assert_a11y_guidelines();

    app.runtime_mut().update(|s, _| {
        s.onboarding.password.text = "pw-secret".into();
        s.switch_login_method();
    });
    app.settle();
    assert!(app.state().onboarding.use_key);
    assert!(app.state().onboarding.password.text.is_empty());
    assert!(app.find_key("api-key").is_some());
    assert!(app.find_key("password").is_none());

    mock.cfg.lock().unwrap().auth_methods = vec!["openid".into()];
    let oidc_only = pollster::block_on(client.server_status()).unwrap();
    app.runtime_mut().update(|s, _| {
        s.switch_login_method();
        s.onboarding.server_status = Some(oidc_only);
    });
    app.settle();
    assert!(app.find_key("sign-in-oidc").is_some());
    assert!(app.find_key("sign-in").is_none());
    assert!(app.find_key("password").is_none());
    app.assert_a11y_guidelines();
}

#[test]
fn scoped_api_key_insufficient_scope_and_reconnect_account_boundaries() {
    let mock = MockAbs::start(MockConfig {
        user_type: "guest".into(),
        can_download: false,
        ..Default::default()
    });
    let client = Client::new(&mock.base_url).unwrap();
    let account =
        pollster::block_on(client.clone().login_with_key("abs_scoped_key_123".into())).unwrap();
    let libraries = pollster::block_on(
        Client::authorized(&account.session)
            .unwrap()
            .fetch_libraries(),
    )
    .unwrap();
    let books = pollster::block_on(
        Client::authorized(&account.session)
            .unwrap()
            .fetch_library_items(&libraries[0].id),
    )
    .unwrap();

    let mut app = drive_ui(|_| {});
    app.runtime_mut().update(move |s, _| {
        s.add_server_source_from_catalog(
            "Guest Lab".into(),
            account,
            libraries.into_iter().next().unwrap(),
            books,
        );
        s.onboarding.open = false;
        s.select_tab(AppTab::Settings);
    });
    app.settle();

    let src_id = app.state().server_sources[0].id.clone();
    let book_id = app.state().books[0].id.clone();
    assert_eq!(
        app.state().server_sources[0].auth_kind,
        ServerAuthKind::ApiKey
    );
    assert!(!app.state().source_allows_download(&src_id));
    assert!(!app.state().source_allows_sync(&src_id));
    assert_eq!(
        app.state().download_status(&book_id),
        DownloadStatus::Unavailable
    );

    app.runtime_mut().update(|s, tx| {
        s.request_sign_out(&src_id);
        s.confirm_account_action(tx);
    });
    app.settle();
    assert!(app.state().client_for(&src_id).is_none());
    assert!(matches!(
        app.state().source_statuses.get(&src_id),
        Some(SourceStatus::Error(_))
    ));
    assert!(app.find_key(&format!("src-reconnect-{src_id}")).is_some());

    app.tap_key(&format!("src-reconnect-{src_id}"));
    app.settle();
    assert!(app.state().onboarding.open);
    assert!(app.state().onboarding.use_key);
}

#[test]
fn password_login_still_creates_password_source() {
    let mock = MockAbs::start(MockConfig::default());
    let client = Client::new(&mock.base_url).unwrap();
    let account = pollster::block_on(client.login("alice", "secret-password")).unwrap();
    let libs = pollster::block_on(
        Client::authorized(&account.session)
            .unwrap()
            .fetch_libraries(),
    )
    .unwrap();
    let books = pollster::block_on(
        Client::authorized(&account.session)
            .unwrap()
            .fetch_library_items(&libs[0].id),
    )
    .unwrap();
    let mut app = drive_ui(|_| {});
    app.runtime_mut().update(move |s, _| {
        s.add_server_source_from_catalog(
            "Home ABS".into(),
            account,
            libs.into_iter().next().unwrap(),
            books,
        );
    });
    assert_eq!(app.state().server_sources.len(), 1);
    assert_eq!(
        app.state().server_sources[0].auth_kind,
        ServerAuthKind::Password
    );
    assert_eq!(app.state().books.len(), 1);
}

#[test]
fn web_oidc_url_targets_auth_openid_with_callback_query() {
    let client = Client::new("https://books.example.com/abs").unwrap();
    assert_eq!(
        client.web_oidc_url("https://books.example.com/oidc-callback.html"),
        "https://books.example.com/abs/auth/openid?callback=https%3A%2F%2Fbooks.example.com%2Foidc-callback.html"
    );
}
