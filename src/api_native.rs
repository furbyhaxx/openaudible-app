use std::sync::OnceLock;
use std::time::Duration;

use url::Url;

use super::{Error, Result, status_error};

pub(super) async fn request(
    method: &str,
    url: Url,
    token: Option<&str>,
    body: Option<String>,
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
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let request = request
        .body(body.unwrap_or_default())
        .map_err(|_| Error("Invalid Audiobookshelf request.".into()))?;
    let mut response = agent.run(request).map_err(|err| match err {
        ureq::Error::StatusCode(status) => status_error(status),
        _ => {
            Error("Could not reach Audiobookshelf. Check the server address and connection.".into())
        }
    })?;
    if !response.status().is_success() {
        return Err(status_error(response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(limit as u64)
        .read_to_vec()
        .map_err(|_| Error("Could not read the Audiobookshelf response.".into()))
}
