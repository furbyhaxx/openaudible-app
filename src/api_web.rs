use js_sys::Uint8Array;
use url::Url;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, RequestInit, RequestRedirect, Response};

use super::{Error, Result, status_error};

pub(super) async fn request(
    method: &str,
    url: Url,
    token: Option<&str>,
    body: Option<String>,
    limit: usize,
) -> Result<Vec<u8>> {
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
    init.set_redirect(RequestRedirect::Error);
    let headers = Headers::new().map_err(unavailable)?;
    if let Some(token) = token {
        headers
            .set("authorization", &format!("Bearer {token}"))
            .map_err(unavailable)?;
    }
    if let Some(body) = body {
        headers
            .set("content-type", "application/json")
            .map_err(unavailable)?;
        init.set_body(&JsValue::from_str(&body));
    }
    init.set_headers(&headers);
    let response: Response = JsFuture::from(window.fetch_with_str_and_init(url.as_str(), &init))
        .await
        .map_err(unavailable)?
        .dyn_into()
        .map_err(unavailable)?;
    if !response.ok() {
        return Err(status_error(response.status()));
    }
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
    let bytes = Uint8Array::new(&buffer);
    if bytes.length() as usize > limit {
        return Err(too_large());
    }
    Ok(bytes.to_vec())
}
