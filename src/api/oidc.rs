use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::net::TcpListener;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use serde::Deserialize;
use url::Url;
use uuid::Uuid;

pub const CUSTOM_REDIRECT_URI: &str = "openaudible://oauth";
pub const WEB_CALLBACK_PATH: &str = "/oidc-callback.html";
pub const OIDC_TIMEOUT_SECS: f64 = 180.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerStatus {
    pub server: String,
    pub server_version: String,
    pub is_init: bool,
    pub auth_methods: Vec<String>,
    pub openid_button_text: Option<String>,
    pub custom_login_message: Option<String>,
}

impl ServerStatus {
    pub fn supports_local(&self) -> bool {
        self.auth_methods.iter().any(|method| method == "local")
    }

    pub fn supports_oidc(&self) -> bool {
        self.auth_methods.iter().any(|method| method == "openid")
    }

    pub fn oidc_button_label(&self) -> Option<&str> {
        self.openid_button_text
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RawStatus {
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub is_init: bool,
    #[serde(default)]
    pub auth_methods: Vec<String>,
    #[serde(default)]
    pub auth_form_data: Option<RawAuthFormData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RawAuthFormData {
    #[serde(default)]
    pub auth_login_custom_message: Option<String>,
    #[serde(default, rename = "authOpenIDButtonText")]
    pub auth_open_id_button_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallbackTarget {
    Loopback { port: u16 },
    CustomScheme,
    WebSameOrigin { origin: String, path: String },
}

#[derive(Clone)]
pub struct OidcChallenge {
    pub server: String,
    pub state: String,
    pub code_verifier: String,
    pub target: CallbackTarget,
    pub expires_at: f64,
}

impl fmt::Debug for OidcChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcChallenge")
            .field("server", &self.server)
            .field("state", &"<redacted>")
            .field("code_verifier", &"<redacted>")
            .field("target", &self.target)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum OidcCallback {
    Code { code: String, state: String },
    Token { token: String },
}

impl fmt::Debug for OidcCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code { .. } => f.write_str("OidcCallback::Code(<redacted>)"),
            Self::Token { .. } => f.write_str("OidcCallback::Token(<redacted>)"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OidcCallbackError {
    Expired,
    Cancelled,
    WrongContext,
    StateMismatch,
    MissingCode,
    MissingToken,
    ProviderError(String),
}

impl fmt::Display for OidcCallbackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Expired => f.write_str(crate::t!("onboarding.oidc_expired")),
            Self::Cancelled => f.write_str(crate::t!("onboarding.oidc_cancelled")),
            Self::WrongContext => f.write_str(crate::t!("onboarding.oidc_wrong_context")),
            Self::StateMismatch => f.write_str(crate::t!("onboarding.oidc_state_mismatch")),
            Self::MissingCode => f.write_str(crate::t!("onboarding.oidc_missing_code")),
            Self::MissingToken => f.write_str(crate::t!("onboarding.oidc_missing_token")),
            Self::ProviderError(code) => {
                write!(
                    f,
                    "{}",
                    crate::tf!("onboarding.oidc_provider_error", "code" => code)
                )
            }
        }
    }
}

pub fn generate_pkce_and_state() -> (String, String, String) {
    let state = random_b64url_32();
    let verifier = random_b64url_32();
    let challenge = pkce_challenge(&verifier);
    (state, verifier, challenge)
}

fn random_b64url_32() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    base64url_no_pad(&bytes)
}

pub fn pkce_challenge(verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    base64url_no_pad(&Sha256::digest(verifier.as_bytes()))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    a.ct_eq(b).into()
}

pub fn validate_callback(
    challenge: &OidcChallenge,
    raw_url: &str,
    now: f64,
) -> std::result::Result<OidcCallback, OidcCallbackError> {
    if now > challenge.expires_at {
        return Err(OidcCallbackError::Expired);
    }
    if raw_url.is_empty()
        || raw_url.len() > 16_384
        || raw_url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(OidcCallbackError::WrongContext);
    }
    let url = Url::parse(raw_url).map_err(|_| OidcCallbackError::WrongContext)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some_and(|frag| !frag.is_empty())
    {
        return Err(OidcCallbackError::WrongContext);
    }

    match &challenge.target {
        CallbackTarget::Loopback { port } => {
            if url.scheme() != "http"
                || url.host_str() != Some("127.0.0.1")
                || url.port() != Some(*port)
                || url.path() != "/oauth/callback"
            {
                return Err(OidcCallbackError::WrongContext);
            }
        }
        CallbackTarget::CustomScheme => {
            if !url.scheme().eq_ignore_ascii_case("openaudible")
                || !url
                    .host_str()
                    .is_some_and(|host| host.eq_ignore_ascii_case("oauth"))
                || !(url.path().is_empty() || url.path() == "/")
            {
                return Err(OidcCallbackError::WrongContext);
            }
        }
        CallbackTarget::WebSameOrigin { origin, path } => {
            if url.origin().ascii_serialization() != *origin || url.path() != *path {
                return Err(OidcCallbackError::WrongContext);
            }
        }
    }

    let mut state: Option<String> = None;
    let mut code: Option<String> = None;
    let mut error: Option<String> = None;
    let mut access_token: Option<String> = None;
    let mut set_token: Option<String> = None;

    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" => {
                if state.replace(value.into_owned()).is_some() {
                    return Err(OidcCallbackError::WrongContext);
                }
            }
            "code" => {
                if code.replace(value.into_owned()).is_some() {
                    return Err(OidcCallbackError::WrongContext);
                }
            }
            "error" => {
                if error.replace(value.into_owned()).is_some() {
                    return Err(OidcCallbackError::WrongContext);
                }
            }
            "accessToken" => {
                if access_token.replace(value.into_owned()).is_some() {
                    return Err(OidcCallbackError::WrongContext);
                }
            }
            "setToken" => {
                if set_token.replace(value.into_owned()).is_some() {
                    return Err(OidcCallbackError::WrongContext);
                }
            }
            _ => {}
        }
    }

    match &challenge.target {
        CallbackTarget::Loopback { .. } | CallbackTarget::CustomScheme => {
            if let Some(returned_state) = &state
                && !constant_time_eq(returned_state.as_bytes(), challenge.state.as_bytes())
            {
                return Err(OidcCallbackError::StateMismatch);
            }
            if let Some(err) = error {
                if err == "access_denied" {
                    return Err(OidcCallbackError::Cancelled);
                }
                return Err(OidcCallbackError::ProviderError(sanitize_oauth_error(&err)));
            }
            let returned_state = state
                .filter(|s| !s.is_empty())
                .ok_or(OidcCallbackError::StateMismatch)?;
            if !constant_time_eq(returned_state.as_bytes(), challenge.state.as_bytes()) {
                return Err(OidcCallbackError::StateMismatch);
            }
            let auth_code = code
                .filter(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_graphic()))
                .ok_or(OidcCallbackError::MissingCode)?;
            Ok(OidcCallback::Code {
                code: auth_code,
                state: returned_state,
            })
        }
        CallbackTarget::WebSameOrigin { .. } => {
            if let Some(err) = error {
                if err == "access_denied" {
                    return Err(OidcCallbackError::Cancelled);
                }
                return Err(OidcCallbackError::ProviderError(sanitize_oauth_error(&err)));
            }
            let token = access_token
                .filter(|t| !t.is_empty())
                .or_else(|| set_token.filter(|t| !t.is_empty()))
                .filter(|t| t.bytes().all(|b| b.is_ascii_graphic()))
                .ok_or(OidcCallbackError::MissingToken)?;
            Ok(OidcCallback::Token { token })
        }
    }
}

pub fn is_oidc_deep_link(link: &str) -> bool {
    Url::parse(link.trim()).is_ok_and(|url| {
        url.scheme().eq_ignore_ascii_case("openaudible")
            && url
                .host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case("oauth"))
    })
}

fn sanitize_oauth_error(code: &str) -> String {
    let cleaned: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "access_denied".into()
    } else {
        cleaned
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopbackWaitError {
    Cancelled,
    Expired,
    Io(String),
}

#[cfg(not(target_arch = "wasm32"))]
pub struct LoopbackListener {
    listener: TcpListener,
    port: u16,
    cancel: Arc<AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl LoopbackListener {
    pub fn bind() -> super::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|err| {
            super::Error::Message(format!("Could not bind local sign-in listener: {err}"))
        })?;
        let port = listener
            .local_addr()
            .map_err(|err| {
                super::Error::Message(format!("Could not inspect sign-in listener: {err}"))
            })?
            .port();
        listener.set_nonblocking(true).map_err(|err| {
            super::Error::Message(format!("Could not configure sign-in listener: {err}"))
        })?;
        Ok(Self {
            listener,
            port,
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/oauth/callback", self.port)
    }

    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn wait(self, timeout: Duration) -> std::result::Result<String, LoopbackWaitError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(LoopbackWaitError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(LoopbackWaitError::Expired);
            }
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 16 * 1024];
                    let mut used = 0usize;
                    loop {
                        match stream.read(&mut buf[used..]) {
                            Ok(0) => break,
                            Ok(n) => {
                                used += n;
                                if buf[..used].windows(4).any(|w| w == b"\r\n\r\n")
                                    || used == buf.len()
                                {
                                    break;
                                }
                            }
                            Err(err)
                                if err.kind() == std::io::ErrorKind::WouldBlock
                                    || err.kind() == std::io::ErrorKind::TimedOut =>
                            {
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    let req = std::str::from_utf8(&buf[..used]).unwrap_or("");
                    let Some(line) = req.lines().next() else {
                        continue;
                    };
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");
                    if method != "GET" {
                        let _ = write_http_response(
                            &mut stream,
                            "405 Method Not Allowed",
                            "Method not allowed.",
                        );
                        continue;
                    }
                    let path_only = target.split('?').next().unwrap_or("");
                    if path_only == "/favicon.ico" {
                        let _ = write_http_response(&mut stream, "404 Not Found", "Not found.");
                        continue;
                    }
                    let full_url = format!("http://127.0.0.1:{}{}", self.port, target);
                    let has_error = Url::parse(&full_url)
                        .is_ok_and(|url| url.query_pairs().any(|(k, _)| k == "error"));
                    let ok = path_only == "/oauth/callback" && !has_error;
                    let (status, msg) = if ok {
                        (
                            "200 OK",
                            "Sign-in complete. Return to OpenAudible and close this tab.",
                        )
                    } else {
                        (
                            "400 Bad Request",
                            "Sign-in could not be completed. Return to OpenAudible for details.",
                        )
                    };
                    let _ = write_http_response(&mut stream, status, msg);
                    return Ok(full_url);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(err) => return Err(LoopbackWaitError::Io(err.to_string())),
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_http_response(
    stream: &mut std::net::TcpStream,
    status: &str,
    message: &str,
) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>OpenAudible</title>\
         <style>body{{font-family:system-ui,sans-serif;background:#141416;color:#f2f2f5;\
         display:grid;place-items:center;min-height:100vh;margin:0;text-align:center;padding:24px}}\
         p{{max-width:360px;line-height:1.5;color:#b5b5be}}</style>\
         <main><h1>OpenAudible</h1><p>{message}</p></main>"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn base64url_no_pad(input: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn challenge(target: CallbackTarget) -> OidcChallenge {
        OidcChallenge {
            server: "https://books.example.com".into(),
            state: "expected-state-123".into(),
            code_verifier: "verifier-secret-456".into(),
            target,
            expires_at: 100.0,
        }
    }

    #[test]
    fn pkce_s256_matches_rfc_7636_appendix_b() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (state, verifier, cc) = generate_pkce_and_state();
        assert_eq!(state.len(), 43);
        assert_eq!(verifier.len(), 43);
        assert_eq!(cc, pkce_challenge(&verifier));
        assert_ne!(state, verifier);
    }

    #[test]
    fn callback_validation_enforces_target_state_expiry_and_errors() {
        let ch = challenge(CallbackTarget::Loopback { port: 43210 });
        assert_eq!(
            validate_callback(
                &ch,
                "http://127.0.0.1:43210/oauth/callback?code=abc&state=expected-state-123",
                50.0,
            ),
            Ok(OidcCallback::Code {
                code: "abc".into(),
                state: "expected-state-123".into(),
            })
        );
        assert_eq!(
            validate_callback(
                &ch,
                "http://127.0.0.1:43210/oauth/callback?code=abc&state=expected-state-123",
                101.0,
            ),
            Err(OidcCallbackError::Expired)
        );
        assert_eq!(
            validate_callback(
                &ch,
                "http://127.0.0.1:43210/oauth/callback?code=abc&state=wrong-state",
                50.0,
            ),
            Err(OidcCallbackError::StateMismatch)
        );
        assert_eq!(
            validate_callback(
                &ch,
                "http://127.0.0.1:43210/oauth/callback?error=access_denied&state=expected-state-123",
                50.0,
            ),
            Err(OidcCallbackError::Cancelled)
        );
        assert_eq!(
            validate_callback(
                &ch,
                "http://127.0.0.1:43210/oauth/callback?error=invalid_client&state=expected-state-123",
                50.0,
            ),
            Err(OidcCallbackError::ProviderError("invalid_client".into()))
        );
        for wrong in [
            "http://127.0.0.1:9999/oauth/callback?code=abc&state=expected-state-123",
            "http://evil.example:43210/oauth/callback?code=abc&state=expected-state-123",
            "https://127.0.0.1:43210/oauth/callback?code=abc&state=expected-state-123",
            "http://127.0.0.1:43210/wrong?code=abc&state=expected-state-123",
            "openaudible://oauth?code=abc&state=expected-state-123",
            "http://user@127.0.0.1:43210/oauth/callback?code=abc&state=expected-state-123",
        ] {
            assert_eq!(
                validate_callback(&ch, wrong, 50.0),
                Err(OidcCallbackError::WrongContext),
                "{wrong}"
            );
        }

        let android = challenge(CallbackTarget::CustomScheme);
        assert_eq!(
            validate_callback(
                &android,
                "openaudible://oauth?code=xyz&state=expected-state-123",
                50.0,
            ),
            Ok(OidcCallback::Code {
                code: "xyz".into(),
                state: "expected-state-123".into(),
            })
        );
        assert_eq!(
            validate_callback(
                &android,
                "openaudible://play?book=1&code=xyz&state=expected-state-123",
                50.0,
            ),
            Err(OidcCallbackError::WrongContext)
        );

        let web = challenge(CallbackTarget::WebSameOrigin {
            origin: "https://books.example.com".into(),
            path: "/oidc-callback.html".into(),
        });
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?setToken=old&accessToken=jwt123",
                50.0,
            ),
            Ok(OidcCallback::Token {
                token: "jwt123".into(),
            })
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://attacker.example/oidc-callback.html?accessToken=jwt123",
                50.0,
            ),
            Err(OidcCallbackError::WrongContext)
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?error=access_denied",
                50.0,
            ),
            Err(OidcCallbackError::Cancelled)
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?error=invalid_client",
                50.0,
            ),
            Err(OidcCallbackError::ProviderError("invalid_client".into()))
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?accessToken=",
                50.0,
            ),
            Err(OidcCallbackError::MissingToken)
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?accessToken=jwt123#frag",
                50.0,
            ),
            Err(OidcCallbackError::WrongContext)
        );
        assert_eq!(
            validate_callback(
                &web,
                "https://books.example.com/oidc-callback.html?accessToken=jwt123",
                101.0,
            ),
            Err(OidcCallbackError::Expired)
        );
    }

    #[test]
    fn oidc_debug_output_never_reveals_secrets() {
        let ch = challenge(CallbackTarget::CustomScheme);
        let debug = format!("{ch:?}");
        assert!(!debug.contains("expected-state-123"));
        assert!(!debug.contains("verifier-secret-456"));
        let cb = OidcCallback::Token {
            token: "super-secret-jwt".into(),
        };
        assert!(!format!("{cb:?}").contains("super-secret-jwt"));
    }
}
