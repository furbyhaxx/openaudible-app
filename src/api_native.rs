use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use url::Url;

use super::{Error, Result, status_error};

struct CancellableReader {
    cursor: Cursor<Vec<u8>>,
    cancel: Option<Arc<AtomicBool>>,
}

impl Read for CancellableReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let cap = buf.len().min(64 * 1024);
        self.cursor.read(&mut buf[..cap])
    }
}

pub(super) async fn request(
    method: &str,
    url: Url,
    token: Option<&str>,
    body: Option<String>,
    limit: usize,
) -> Result<Vec<u8>> {
    super::json_request(method, url, token, None, body, limit)
        .await?
        .checked()
}

pub(super) struct OidcRedirect {
    pub location: String,
    pub cookies: String,
}

pub(super) enum OidcRedirectError {
    RejectedRedirectUri,
    Error(Error),
}

pub(super) async fn start_oidc_redirect(
    url: Url,
) -> std::result::Result<OidcRedirect, OidcRedirectError> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into()
    });
    let request = ureq::http::Request::builder()
        .method("GET")
        .uri(url.as_str())
        .body(String::new())
        .map_err(|_| {
            OidcRedirectError::Error(Error::Message("Invalid OpenID Connect request.".into()))
        })?;
    let mut response = agent
        .run(request)
        .map_err(|_| OidcRedirectError::Error(Error::Offline))?;
    let status = response.status().as_u16();
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                OidcRedirectError::Error(Error::Message(
                    "Audiobookshelf did not return an OpenID login URL.".into(),
                ))
            })?;
        let parsed = Url::parse(&location).map_err(|_| {
            OidcRedirectError::Error(Error::Message(
                "Audiobookshelf returned an invalid OpenID login URL.".into(),
            ))
        })?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host().is_none()
            || location
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(OidcRedirectError::Error(Error::Message(
                "Audiobookshelf returned an unsafe OpenID login URL.".into(),
            )));
        }
        let cookies = collect_cookies(response.headers().get_all("set-cookie"));
        if cookies.is_empty() {
            return Err(OidcRedirectError::Error(Error::Message(
                "Audiobookshelf did not start an OpenID sign-in session.".into(),
            )));
        }
        return Ok(OidcRedirect { location, cookies });
    }
    if status == 400 {
        let body = response
            .body_mut()
            .with_config()
            .limit(4096)
            .read_to_string()
            .unwrap_or_default();
        if body.contains("redirect_uri") {
            return Err(OidcRedirectError::RejectedRedirectUri);
        }
        return Err(OidcRedirectError::Error(Error::Message(
            "OpenID Connect sign-in could not be started on this server.".into(),
        )));
    }
    if status == 404 {
        return Err(OidcRedirectError::Error(Error::Message(
            "OpenID Connect is not enabled on this Audiobookshelf server.".into(),
        )));
    }
    Err(OidcRedirectError::Error(status_error(status)))
}

pub(super) async fn request_with_cookies(
    method: &str,
    url: Url,
    cookies: &str,
    extra_header: Option<(&str, &str)>,
    limit: usize,
) -> Result<Vec<u8>> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .max_redirects(0)
            .build()
            .into()
    });

    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(url.as_str());
    if !cookies.is_empty() {
        request = request.header("cookie", cookies);
    }
    if let Some((name, value)) = extra_header {
        request = request.header(name, value);
    }
    let request = request
        .body(String::new())
        .map_err(|_| Error::Message("Invalid Audiobookshelf request.".into()))?;
    let mut response = agent.run(request).map_err(|err| match err {
        ureq::Error::StatusCode(status) => status_error(status),
        _ => Error::Offline,
    })?;
    if !response.status().is_success() {
        return Err(status_error(response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit as u64)
        .read_to_vec()
        .map_err(|_| Error::InvalidResponse)
}

fn collect_cookies<'a>(headers: impl IntoIterator<Item = &'a ureq::http::HeaderValue>) -> String {
    let mut pairs = Vec::new();
    for header in headers {
        let Ok(raw) = header.to_str() else {
            continue;
        };
        let pair = raw.split(';').next().unwrap_or("").trim();
        if let Some((name, value)) = pair.split_once('=')
            && !name.trim().is_empty()
            && !value.is_empty()
        {
            pairs.push(pair.to_owned());
        }
    }
    pairs.join("; ")
}

pub(super) async fn poll_request(
    method: &str,
    url: Url,
    body: Option<String>,
    content_type: Option<&str>,
    limit: usize,
    long_poll: bool,
) -> Result<Vec<u8>> {
    request_raw(
        method,
        url,
        None,
        None,
        content_type,
        body.unwrap_or_default().into_bytes(),
        limit,
        if long_poll { 65 } else { 12 },
        None,
    )
    .await?
    .checked()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn request_raw(
    method: &str,
    url: Url,
    token: Option<&str>,
    cookie: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
    limit: usize,
    timeout_secs: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<super::RawResponse> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Err(Error::Message("Request cancelled.".into()));
    }
    let agent = if timeout_secs == 12 {
        AGENT
            .get_or_init(|| {
                ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(12)))
                    .http_status_as_error(false)
                    .max_redirects(0)
                    .build()
                    .into()
            })
            .clone()
    } else {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(timeout_secs)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into()
    };
    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(url.as_str());
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(ct) = content_type {
        request = request.header("content-type", ct);
    }
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let send_body = if body.is_empty() && content_type.is_none() {
        ureq::SendBody::none()
    } else {
        request = request.header("content-length", body.len().to_string());
        ureq::SendBody::from_owned_reader(CancellableReader {
            cursor: Cursor::new(body),
            cancel: cancel.clone(),
        })
    };
    let request = request
        .body(send_body)
        .map_err(|_| Error::Message("Invalid Audiobookshelf request.".into()))?;
    let mut response = agent.run(request).map_err(|err| {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Error::Message("Request cancelled.".into());
        }
        match err {
            ureq::Error::StatusCode(status) => status_error(status),
            _ => Error::Offline,
        }
    })?;
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Err(Error::Message("Request cancelled.".into()));
    }
    let status = response.status().as_u16();
    let share_cookie = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|raw| raw.split(';').next())
        .find(|pair| pair.trim_start().starts_with("share_session_id="))
        .map(|pair| pair.trim().to_owned());
    let bytes = response
        .body_mut()
        .with_config()
        .limit(limit as u64)
        .read_to_vec()
        .map_err(|_| Error::InvalidResponse)?;
    Ok(super::RawResponse {
        status,
        share_cookie,
        bytes,
    })
}
