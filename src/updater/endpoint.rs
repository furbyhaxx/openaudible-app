//! Resolves which release listing the updater talks to.
//!
//! Release builds always use the public GitHub Releases API; nothing in the environment or on disk
//! can redirect them. Debug builds never contact the public API: they need an injected test
//! endpoint (`OPENAUDIBLE_UPDATE_API_URL`, or the file `update-endpoint.txt` in the app's config
//! directory for installed Android test builds) whose origin is loopback or the Android emulator
//! host. A missing or invalid endpoint is an error, and the origin is verified before any request.

/// Resolved release-listing location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateEndpoint {
    /// Listing URL to fetch.
    pub url: String,
    /// Origin (`scheme://host:port`) that listing and asset URLs must share; set for injected
    /// endpoints only.
    injected_origin: Option<String>,
}

impl UpdateEndpoint {
    #[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
    fn public() -> Self {
        use super::DEFAULT_GITHUB_REPO;
        Self {
            url: format!("https://api.github.com/repos/{DEFAULT_GITHUB_REPO}/releases/latest"),
            injected_origin: None,
        }
    }

    /// Rejects an asset URL that leaves the injected origin, so a fixture listing can never send
    /// the download to another host.
    pub fn check_download_url(&self, url: &str) -> Result<(), String> {
        let Some(origin) = &self.injected_origin else {
            return Ok(());
        };
        match origin_of(url) {
            Some(found) if &found == origin => Ok(()),
            _ => Err(format!(
                "Update asset URL is outside the test endpoint origin {origin}."
            )),
        }
    }
}

/// Origin of a URL, or `None` when it has no host or an unsupported scheme.
#[cfg(any(debug_assertions, test))]
fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default()?;
    Some(format!("{}://{host}:{port}", parsed.scheme()))
}

#[cfg(not(any(debug_assertions, test)))]
fn origin_of(_url: &str) -> Option<String> {
    None
}

#[cfg(any(debug_assertions, test))]
fn allowed_test_host(url: &url::Url) -> bool {
    use url::Host;
    match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip == std::net::Ipv4Addr::new(10, 0, 2, 2),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Validates an injected endpoint: HTTP(S) to loopback or the Android emulator host only.
#[cfg(any(debug_assertions, test))]
fn injected(raw: &str) -> Result<UpdateEndpoint, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("The injected update endpoint is empty.".into());
    }
    let parsed = url::Url::parse(raw)
        .map_err(|e| format!("The injected update endpoint is not a valid URL: {e}"))?;
    if !allowed_test_host(&parsed) {
        return Err("The injected update endpoint must be loopback or 10.0.2.2.".into());
    }
    let origin = origin_of(raw)
        .ok_or_else(|| "The injected update endpoint must use http or https.".to_string())?;
    Ok(UpdateEndpoint {
        url: raw.to_owned(),
        injected_origin: Some(origin),
    })
}

/// Picks the endpoint from the injected sources, the environment first. `None` means nothing was
/// injected, which is an error in debug builds.
#[cfg(any(debug_assertions, test))]
fn from_sources(env: Option<&str>, file: Option<&str>) -> Result<UpdateEndpoint, String> {
    match env.or(file) {
        Some(raw) => injected(raw),
        None => Err(
            "Debug builds only check updates against an injected test endpoint \
             (OPENAUDIBLE_UPDATE_API_URL or update-endpoint.txt in the config directory)."
                .into(),
        ),
    }
}

/// Resolves the endpoint for this build.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
pub fn resolve() -> Result<UpdateEndpoint, String> {
    let env = std::env::var("OPENAUDIBLE_UPDATE_API_URL").ok();
    let file = hobel::dirs::AppDirs::new(crate::sources::STORAGE_APP_ID)
        .and_then(|dirs| std::fs::read_to_string(dirs.config().join("update-endpoint.txt")).ok());
    from_sources(env.as_deref(), file.as_deref())
}

/// Resolves the endpoint for this build.
#[cfg(not(all(debug_assertions, not(target_arch = "wasm32"))))]
pub fn resolve() -> Result<UpdateEndpoint, String> {
    Ok(UpdateEndpoint::public())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_endpoint_accepts_only_loopback_and_emulator_hosts() {
        for ok in [
            "http://127.0.0.1:8123/latest",
            "http://localhost:9000/x",
            "http://[::1]:9000/x",
            "http://10.0.2.2:8123/latest",
        ] {
            assert!(injected(ok).is_ok(), "{ok}");
        }
        for bad in [
            "https://api.github.com/repos/furbyhaxx/openaudible-app/releases/latest",
            "http://192.168.1.5:8123/latest",
            "http://127.0.0.1.evil.example/latest",
            "ftp://127.0.0.1/latest",
            "file:///etc/passwd",
            "not a url",
            "",
            "   ",
        ] {
            assert!(injected(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn missing_injection_fails_closed_and_environment_wins() {
        assert!(from_sources(None, None).is_err());
        assert!(from_sources(Some(""), Some("http://127.0.0.1:1/a")).is_err());
        let ep = from_sources(Some("http://127.0.0.1:1/a"), Some("http://127.0.0.1:2/b")).unwrap();
        assert_eq!(ep.url, "http://127.0.0.1:1/a");
        let ep = from_sources(None, Some("http://10.0.2.2:2/b\n")).unwrap();
        assert_eq!(ep.url, "http://10.0.2.2:2/b");
    }

    #[test]
    fn downloads_must_stay_on_the_injected_origin() {
        let ep = injected("http://127.0.0.1:8123/latest").unwrap();
        assert!(ep.check_download_url("http://127.0.0.1:8123/a.apk").is_ok());
        assert!(
            ep.check_download_url("http://127.0.0.1:8124/a.apk")
                .is_err()
        );
        assert!(
            ep.check_download_url("https://127.0.0.1:8123/a.apk")
                .is_err()
        );
        assert!(
            ep.check_download_url("https://github.com/furbyhaxx/a.apk")
                .is_err()
        );
    }
}
