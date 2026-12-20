//! Web (`wasm32`) UPnP AV / DLNA HTTP/SOAP receiver transport via browser `fetch`.
//!
//! Browsers cannot transmit UDP multicast SSDP packets, so network discovery reports
//! `supported: false` while manual / same-origin / CORS receiver URLs use the exact
//! same UPnP XML and SOAP protocol as native builds.

use js_sys::Uint8Array;
use url::Url;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestCredentials, RequestInit, RequestRedirect, Response};

use super::{
    DESCRIPTION_LIMIT, DiscoveryResult, ReceiverDevice, ReceiverError, SOAP_LIMIT,
    parse_device_description, parse_soap_fault, sanitize_receiver_url, validate_http_url,
};

pub(super) async fn discover() -> DiscoveryResult {
    DiscoveryResult {
        supported: false,
        devices: Vec::new(),
    }
}

fn resolve_web_receiver_url(raw_url: &str) -> Result<Url, ReceiverError> {
    let trimmed = raw_url.trim();
    if trimmed.starts_with('/') {
        let window = web_sys::window()
            .ok_or_else(|| ReceiverError::Network("No browser window is available.".into()))?;
        let base_href = window
            .location()
            .href()
            .map_err(|_| ReceiverError::InvalidUrl("Could not read browser location.".into()))?;
        let base = Url::parse(&base_href)
            .map_err(|_| ReceiverError::InvalidUrl("Invalid browser location URL.".into()))?;
        let joined = base
            .join(trimmed)
            .map_err(|_| ReceiverError::InvalidUrl("Enter a valid receiver URL.".into()))?;
        validate_http_url(&joined)?;
        return Ok(joined);
    }
    sanitize_receiver_url(trimmed)
}

pub(super) async fn probe_url(
    raw_url: &str,
    manual: bool,
) -> Result<ReceiverDevice, ReceiverError> {
    let url = resolve_web_receiver_url(raw_url)?;
    let (status, text) = fetch_text("GET", &url, &[], None, DESCRIPTION_LIMIT).await?;
    if !(200..300).contains(&status) {
        return Err(ReceiverError::Network(format!(
            "Receiver returned HTTP {status} for its description."
        )));
    }
    parse_device_description(&url, &text, manual)
}

pub(super) async fn send_soap_action(
    url: &Url,
    service_type: &str,
    action: &str,
    envelope: &str,
) -> Result<String, ReceiverError> {
    let soap_action = format!("\"{service_type}#{action}\"");
    let headers = [
        ("content-type", "text/xml; charset=\"utf-8\""),
        ("soapaction", soap_action.as_str()),
    ];
    let (status, text) = fetch_text("POST", url, &headers, Some(envelope), SOAP_LIMIT).await?;
    if (200..300).contains(&status) {
        return Ok(text);
    }
    if status == 500
        && let Some(fault) = parse_soap_fault(&text)
    {
        return Err(fault);
    }
    Err(ReceiverError::Network(format!(
        "Receiver returned HTTP {status} for {action}."
    )))
}

async fn fetch_text(
    method: &str,
    url: &Url,
    header_pairs: &[(&str, &str)],
    body: Option<&str>,
    limit: usize,
) -> Result<(u16, String), ReceiverError> {
    let net_err = |_| {
        ReceiverError::Network(
            "Could not reach the receiver. Check the URL, local network, and browser CORS settings."
                .into(),
        )
    };
    let window = web_sys::window()
        .ok_or_else(|| ReceiverError::Network("No browser window is available.".into()))?;
    let init = RequestInit::new();
    init.set_method(method);
    init.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(5_000)));
    init.set_redirect(RequestRedirect::Error);
    init.set_credentials(RequestCredentials::Omit);
    let headers = Headers::new().map_err(net_err)?;
    for &(name, value) in header_pairs {
        headers.set(name, value).map_err(net_err)?;
    }
    if let Some(body) = body {
        init.set_body(&JsValue::from_str(body));
    }
    init.set_headers(&headers);

    let response: Response = JsFuture::from(window.fetch_with_str_and_init(url.as_str(), &init))
        .await
        .map_err(net_err)?
        .dyn_into()
        .map_err(net_err)?;
    let status = response.status();
    if response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| n > limit)
    {
        return Err(ReceiverError::Parse(
            "The receiver response exceeded the size limit.".into(),
        ));
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(net_err)?)
        .await
        .map_err(net_err)?;
    let bytes = Uint8Array::new(&buffer);
    if bytes.length() as usize > limit {
        return Err(ReceiverError::Parse(
            "The receiver response exceeded the size limit.".into(),
        ));
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| ReceiverError::Parse("Receiver response is not valid UTF-8.".into()))?;
    Ok((status, text))
}
