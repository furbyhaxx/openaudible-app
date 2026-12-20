use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use js_sys::Uint8Array;
use url::Url;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestInit, RequestRedirect, Response};

use super::{Error, RawResponse, Result};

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

pub(super) async fn poll_request(
    method: &str,
    url: Url,
    body: Option<String>,
    content_type: Option<&str>,
    limit: usize,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<Vec<u8>> {
    send(
        method,
        url,
        None,
        content_type,
        body.unwrap_or_default().into_bytes(),
        limit,
        signal,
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
    _cookie: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
    limit: usize,
    timeout_secs: u64,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<RawResponse> {
    let signal = web_sys::AbortSignal::timeout_with_u32((timeout_secs * 1000) as u32);
    send(
        method,
        url,
        token,
        content_type,
        body,
        limit,
        Some(&signal),
        cancel,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn send(
    method: &str,
    url: Url,
    token: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
    limit: usize,
    signal: Option<&web_sys::AbortSignal>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<RawResponse> {
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Err(Error("Request cancelled.".into()));
    }
    let unavailable = |_| {
        Error(
            "Could not reach Audiobookshelf. Check the connection and browser CORS settings."
                .into(),
        )
    };
    let window =
        web_sys::window().ok_or_else(|| Error("No browser window is available.".into()))?;
    let init = RequestInit::new();
    init.set_method(method);
    init.set_signal(signal);
    init.set_redirect(RequestRedirect::Error);
    let headers = Headers::new().map_err(unavailable)?;
    if let Some(token) = token {
        headers
            .set("authorization", &format!("Bearer {token}"))
            .map_err(unavailable)?;
    }
    if let Some(ct) = content_type {
        headers.set("content-type", ct).map_err(unavailable)?;
    }
    if !body.is_empty() || content_type.is_some() {
        let array = Uint8Array::from(body.as_slice());
        let body_val: JsValue = array.into();
        init.set_body(&body_val);
    }
    init.set_headers(&headers);
    let response: Response = JsFuture::from(window.fetch_with_str_and_init(url.as_str(), &init))
        .await
        .map_err(unavailable)?
        .dyn_into()
        .map_err(unavailable)?;
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Err(Error("Request cancelled.".into()));
    }
    let status = response.status();
    let too_large = || Error("The Audiobookshelf response is too large.".into());
    if response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| n > limit)
    {
        return Err(too_large());
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(unavailable)?)
        .await
        .map_err(unavailable)?;
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        return Err(Error("Request cancelled.".into()));
    }
    let bytes = Uint8Array::new(&buffer);
    if bytes.length() as usize > limit {
        return Err(too_large());
    }
    Ok(RawResponse {
        status,
        share_cookie: None,
        bytes: bytes.to_vec(),
    })
}

#[wasm_bindgen::prelude::wasm_bindgen(module = "/web/oa-media.js")]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(catch)]
    async fn enable(worker_url: &str) -> std::result::Result<JsValue, JsValue>;
    fn ready() -> bool;
    fn authorize(base: &str, token: &str, url: &str) -> String;
    fn revoke(base: &str, token: &str);
    #[wasm_bindgen(js_name = revokeAll)]
    fn revoke_all();
}

/// Where the media worker script sits, relative to the page.
const MEDIA_WORKER: &str = "oa-media-sw.js";

/// Starts the worker that adds the account to audio requests. Media elements cannot send an
/// Authorization header, and the account must not travel in the URL.
pub(super) async fn enable_media() -> Result<()> {
    enable(MEDIA_WORKER).await.map(drop).map_err(|error| {
        let reason = error.dyn_ref::<js_sys::Error>().map_or_else(
            || "it could not start".to_owned(),
            |error| String::from(error.message()),
        );
        Error(format!(
            "Audio playback is unavailable in this browser session: {reason}"
        ))
    })
}

/// Lets the media worker use `token` for audio requests to the server at `base`.
pub(super) fn authorize_media(base: &Url, token: &str, url: &Url) -> Result<String> {
    if !ready() {
        return Err(Error(
            "Audio playback is unavailable until the browser media worker runs. Reload the page."
                .into(),
        ));
    }
    Ok(authorize(base.as_str(), token, url.as_str()))
}

/// Stops the media worker from using the account for the server at `base`.
pub(super) fn revoke_media(base: &Url, token: &str) {
    revoke(base.as_str(), token);
}

/// Stops the media worker from using any account.
pub(super) fn revoke_all_media() {
    revoke_all();
}
