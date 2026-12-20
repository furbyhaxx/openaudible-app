//! Network audio receiver discovery and control using UPnP AV / DLNA MediaRenderer.
//!
//! Linux and Android discover `MediaRenderer:1` / `AVTransport:1` receivers via SSDP and
//! control them over HTTP/SOAP; the web target uses the same HTTP/SOAP protocol via `fetch`
//! for manually connected or same-origin/CORS receivers while reporting that browsers cannot
//! send SSDP multicast discovery packets.

use std::fmt;

use roxmltree::{Document, Node};
use url::Url;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
use native as backend;
#[cfg(target_arch = "wasm32")]
use web as backend;

#[cfg(not(target_arch = "wasm32"))]
pub use native::discover_ssdp_at;

const AV_TRANSPORT_PREFIX: &str = "urn:schemas-upnp-org:service:AVTransport:";
const RENDERING_CONTROL_PREFIX: &str = "urn:schemas-upnp-org:service:RenderingControl:";
pub(crate) const DESCRIPTION_LIMIT: usize = 256 * 1024;
pub(crate) const SOAP_LIMIT: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiverDevice {
    pub id: String,
    pub friendly_name: String,
    pub manufacturer: String,
    pub model_name: String,
    pub description_url: String,
    pub av_transport_url: String,
    pub av_transport_type: String,
    pub rendering_control_url: Option<String>,
    pub rendering_control_type: Option<String>,
    pub host_label: String,
    pub manual: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReceiverTransportState {
    Playing,
    Paused,
    Stopped,
    Transitioning,
    NoMedia,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReceiverStatus {
    pub transport: ReceiverTransportState,
    pub position: f64,
    pub duration: f64,
    pub track_uri: String,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadOutcome {
    pub seek_pending: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DiscoveryResult {
    pub supported: bool,
    pub devices: Vec<ReceiverDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReceiverError {
    InvalidUrl(String),
    Unsupported(String),
    Network(String),
    SoapFault { code: String, description: String },
    Parse(String),
}

impl ReceiverError {
    pub fn is_connection_loss(&self) -> bool {
        matches!(self, Self::Network(_))
    }
}

impl fmt::Display for ReceiverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(msg)
            | Self::Unsupported(msg)
            | Self::Network(msg)
            | Self::Parse(msg) => f.write_str(msg),
            Self::SoapFault { code, description } => {
                if description.is_empty() {
                    write!(f, "Receiver rejected command (UPnP {code}).")
                } else {
                    write!(f, "Receiver rejected command: {description} ({code}).")
                }
            }
        }
    }
}

impl std::error::Error for ReceiverError {}

/// Validates a user-entered or discovered UPnP device description URL.
pub fn sanitize_receiver_url(raw: &str) -> Result<Url, ReceiverError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ReceiverError::InvalidUrl(
            "Enter a receiver description URL (http:// or https://).".into(),
        ));
    }
    let url = Url::parse(trimmed).map_err(|_| {
        ReceiverError::InvalidUrl("Enter a valid receiver URL (http:// or https://).".into())
    })?;
    validate_http_url(&url)?;
    Ok(url)
}

fn validate_http_url(url: &Url) -> Result<(), ReceiverError> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ReceiverError::InvalidUrl(
            "Receiver URLs must use http:// or https:// without embedded credentials.".into(),
        ));
    }
    Ok(())
}

/// Ensures an audio stream URL sent to an external receiver carries no account token,
/// embedded credentials, or private authenticated file route.
pub fn assert_stream_url_isolated(raw: &str) -> Result<Url, ReceiverError> {
    let url = Url::parse(raw.trim()).map_err(|_| {
        ReceiverError::InvalidUrl("Cannot send an invalid stream URL to a receiver.".into())
    })?;
    validate_http_url(&url)?;
    for (key, _) in url.query_pairs() {
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "token"
                | "auth"
                | "apikey"
                | "api_key"
                | "key"
                | "secret"
                | "password"
                | "access_token"
        ) {
            return Err(ReceiverError::Unsupported(
                "Refused to send a credential-bearing URL to a network receiver.".into(),
            ));
        }
    }
    let path = url.path();
    if path.contains("/api/items/") && path.contains("/file/") {
        return Err(ReceiverError::Unsupported(
            "Refused to send a private authenticated file URL to a network receiver.".into(),
        ));
    }
    Ok(url)
}

/// Parses a UPnP device description XML document into a `ReceiverDevice`.
pub fn parse_device_description(
    base_url: &Url,
    xml: &str,
    manual: bool,
) -> Result<ReceiverDevice, ReceiverError> {
    validate_http_url(base_url)?;
    let doc = Document::parse(xml)
        .map_err(|err| ReceiverError::Parse(format!("Invalid receiver XML: {err}")))?;
    let root = doc.root_element();

    let url_base = child_text(root, "URLBase")
        .and_then(|raw| Url::parse(raw.trim()).ok())
        .filter(|u| {
            u.scheme() == base_url.scheme()
                && u.host_str() == base_url.host_str()
                && u.username().is_empty()
                && u.password().is_none()
        })
        .unwrap_or_else(|| base_url.clone());

    let device_node = find_media_renderer_device(root).ok_or_else(|| {
        ReceiverError::Unsupported(
            "This device does not advertise a UPnP AVTransport media receiver.".into(),
        )
    })?;

    let (av_type, av_control) = find_service(device_node, AV_TRANSPORT_PREFIX, &url_base, base_url)
        .ok_or_else(|| {
            ReceiverError::Unsupported(
                "This UPnP device does not provide an AVTransport control service.".into(),
            )
        })?;
    let rendering = find_service(device_node, RENDERING_CONTROL_PREFIX, &url_base, base_url);

    let friendly_name = child_text(device_node, "friendlyName")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| host_label(base_url));
    let manufacturer = child_text(device_node, "manufacturer")
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    let model_name = child_text(device_node, "modelName")
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    let id = child_text(device_node, "UDN")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| base_url.as_str().to_owned());

    Ok(ReceiverDevice {
        id,
        friendly_name,
        manufacturer,
        model_name,
        description_url: base_url.as_str().to_owned(),
        av_transport_url: av_control.into(),
        av_transport_type: av_type,
        rendering_control_url: rendering.as_ref().map(|(_, url)| url.as_str().to_owned()),
        rendering_control_type: rendering.map(|(ty, _)| ty),
        host_label: host_label(base_url),
        manual,
    })
}

fn host_label(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => url.as_str().to_owned(),
    }
}

fn child_text<'a>(node: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .and_then(|n| n.text())
}

fn find_media_renderer_device<'a>(root: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    let device = root
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "device")?;
    find_av_device_recursive(device)
}

fn find_av_device_recursive<'a>(device: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    if has_service_prefix(device, AV_TRANSPORT_PREFIX) {
        return Some(device);
    }
    if let Some(list) = device
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "deviceList")
    {
        for child in list
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "device")
        {
            if let Some(found) = find_av_device_recursive(child) {
                return Some(found);
            }
        }
    }
    None
}

fn has_service_prefix<'a>(device: Node<'a, 'a>, prefix: &str) -> bool {
    let Some(list) = device
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "serviceList")
    else {
        return false;
    };
    list.children()
        .filter(|n| n.is_element() && n.tag_name().name() == "service")
        .any(|svc| {
            child_text(svc, "serviceType").is_some_and(|ty| ty.trim().starts_with(prefix))
                && child_text(svc, "controlURL").is_some_and(|u| !u.trim().is_empty())
        })
}

fn find_service<'a>(
    device: Node<'a, 'a>,
    prefix: &str,
    url_base: &Url,
    origin_url: &Url,
) -> Option<(String, Url)> {
    let list = device
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "serviceList")?;
    for svc in list
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "service")
    {
        let Some(ty) = child_text(svc, "serviceType").map(str::trim) else {
            continue;
        };
        if !ty.starts_with(prefix) {
            continue;
        }
        let Some(raw_control) = child_text(svc, "controlURL").map(str::trim) else {
            continue;
        };
        if raw_control.is_empty() {
            continue;
        }
        let Ok(resolved) = url_base.join(raw_control) else {
            continue;
        };
        if validate_http_url(&resolved).is_err() {
            continue;
        }
        if resolved.scheme() != origin_url.scheme() || resolved.host_str() != origin_url.host_str()
        {
            continue;
        }
        return Some((ty.to_owned(), resolved));
    }
    None
}

pub fn format_upnp_time(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem = total % 60;
    format!("{hours}:{mins:02}:{rem:02}")
}

pub fn parse_upnp_time(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("NOT_IMPLEMENTED") {
        return None;
    }
    let trimmed = trimmed.strip_prefix('+').unwrap_or(trimmed);
    let mut parts = trimmed.split(':');
    let first = parts.next()?.parse::<f64>().ok()?;
    let second = parts.next()?.parse::<f64>().ok()?;
    let third = parts.next()?.parse::<f64>().ok()?;
    if parts.next().is_some()
        || !first.is_finite()
        || !second.is_finite()
        || !third.is_finite()
        || first < 0.0
        || second < 0.0
        || third < 0.0
    {
        return None;
    }
    Some(first * 3600.0 + second * 60.0 + third)
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn build_didl_lite(
    title: &str,
    author: &str,
    track_url: &str,
    mime_type: &str,
    duration_secs: f64,
) -> Result<String, ReceiverError> {
    let isolated = assert_stream_url_isolated(track_url)?;
    let mime = if mime_type.trim().is_empty() {
        "audio/mpeg"
    } else {
        mime_type.trim()
    };
    let protocol_info = format!("http-get:*:{mime}:*");
    let duration_attr = if duration_secs.is_finite() && duration_secs > 0.0 {
        format!(r#" duration="{}""#, format_upnp_time(duration_secs))
    } else {
        String::new()
    };
    let creator_xml = if author.trim().is_empty() {
        String::new()
    } else {
        format!(
            "<dc:creator>{a}</dc:creator><upnp:artist>{a}</upnp:artist>",
            a = escape_xml(author.trim())
        )
    };
    Ok(format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="openaudible-item" parentID="0" restricted="1"><dc:title>{title}</dc:title>{creator}<upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo="{proto}"{dur}>{uri}</res></item></DIDL-Lite>"#,
        title = escape_xml(title.trim()),
        creator = creator_xml,
        proto = escape_xml(&protocol_info),
        dur = duration_attr,
        uri = escape_xml(isolated.as_str()),
    ))
}

fn soap_envelope(service_type: &str, action: &str, args_xml: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service_type}">{args_xml}</u:{action}></s:Body></s:Envelope>"#
    )
}

fn find_descendant_text<'a>(doc: &'a Document<'a>, tag: &str) -> Option<&'a str> {
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
}

pub fn parse_soap_fault(xml: &str) -> Option<ReceiverError> {
    let doc = Document::parse(xml).ok()?;
    let fault = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Fault")?;
    let code = fault
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "errorCode")
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            fault
                .descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "faultcode")
                .and_then(|n| n.text())
                .map(str::trim)
        })
        .unwrap_or("500")
        .to_owned();
    let description = fault
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "errorDescription")
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            fault
                .descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "faultstring")
                .and_then(|n| n.text())
                .map(str::trim)
        })
        .unwrap_or_default()
        .to_owned();
    Some(ReceiverError::SoapFault { code, description })
}

pub fn parse_transport_state(xml: &str) -> Result<ReceiverTransportState, ReceiverError> {
    let doc = Document::parse(xml)
        .map_err(|err| ReceiverError::Parse(format!("Invalid GetTransportInfo XML: {err}")))?;
    let state = find_descendant_text(&doc, "CurrentTransportState")
        .map(str::trim)
        .unwrap_or_default();
    Ok(match state {
        "PLAYING" => ReceiverTransportState::Playing,
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => ReceiverTransportState::Paused,
        "STOPPED" => ReceiverTransportState::Stopped,
        "TRANSITIONING" => ReceiverTransportState::Transitioning,
        "NO_MEDIA_PRESENT" => ReceiverTransportState::NoMedia,
        _ => ReceiverTransportState::Unknown,
    })
}

pub fn parse_position_info(xml: &str) -> Result<(f64, f64, String), ReceiverError> {
    let doc = Document::parse(xml)
        .map_err(|err| ReceiverError::Parse(format!("Invalid GetPositionInfo XML: {err}")))?;
    let rel = find_descendant_text(&doc, "RelTime")
        .and_then(parse_upnp_time)
        .or_else(|| find_descendant_text(&doc, "AbsTime").and_then(parse_upnp_time))
        .unwrap_or(0.0);
    let dur = find_descendant_text(&doc, "TrackDuration")
        .and_then(parse_upnp_time)
        .unwrap_or(0.0);
    let uri = find_descendant_text(&doc, "TrackURI")
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    Ok((rel, dur, uri))
}

pub fn parse_volume(xml: &str) -> Result<u8, ReceiverError> {
    let doc = Document::parse(xml)
        .map_err(|err| ReceiverError::Parse(format!("Invalid GetVolume XML: {err}")))?;
    let raw = find_descendant_text(&doc, "CurrentVolume")
        .map(str::trim)
        .ok_or_else(|| ReceiverError::Parse("Missing CurrentVolume in response.".into()))?;
    let parsed = raw
        .parse::<u16>()
        .map_err(|_| ReceiverError::Parse("Invalid CurrentVolume value.".into()))?;
    Ok(parsed.min(100) as u8)
}

pub fn parse_mute(xml: &str) -> Result<bool, ReceiverError> {
    let doc = Document::parse(xml)
        .map_err(|err| ReceiverError::Parse(format!("Invalid GetMute XML: {err}")))?;
    let raw = find_descendant_text(&doc, "CurrentMute")
        .map(str::trim)
        .ok_or_else(|| ReceiverError::Parse("Missing CurrentMute in response.".into()))?;
    Ok(raw == "1" || raw.eq_ignore_ascii_case("true"))
}

pub async fn discover() -> DiscoveryResult {
    backend::discover().await
}

pub async fn probe_url(raw_url: &str, manual: bool) -> Result<ReceiverDevice, ReceiverError> {
    backend::probe_url(raw_url, manual).await
}

async fn av_action(
    device: &ReceiverDevice,
    action: &str,
    args_xml: &str,
) -> Result<String, ReceiverError> {
    let url = Url::parse(&device.av_transport_url)
        .map_err(|_| ReceiverError::InvalidUrl("Invalid receiver AVTransport URL.".into()))?;
    let envelope = soap_envelope(&device.av_transport_type, action, args_xml);
    backend::send_soap_action(&url, &device.av_transport_type, action, &envelope).await
}

async fn rc_action(
    device: &ReceiverDevice,
    action: &str,
    args_xml: &str,
) -> Result<String, ReceiverError> {
    let (Some(raw_url), Some(ty)) = (
        device.rendering_control_url.as_deref(),
        device.rendering_control_type.as_deref(),
    ) else {
        return Err(ReceiverError::Unsupported(
            "This receiver does not expose volume controls.".into(),
        ));
    };
    let url = Url::parse(raw_url)
        .map_err(|_| ReceiverError::InvalidUrl("Invalid receiver RenderingControl URL.".into()))?;
    let envelope = soap_envelope(ty, action, args_xml);
    backend::send_soap_action(&url, ty, action, &envelope).await
}

#[allow(clippy::too_many_arguments)]
pub async fn load_and_play(
    device: &ReceiverDevice,
    title: &str,
    author: &str,
    track_url: &str,
    mime_type: &str,
    duration_secs: f64,
    seek_secs: Option<f64>,
    start_playing: bool,
) -> Result<LoadOutcome, ReceiverError> {
    let isolated = assert_stream_url_isolated(track_url)?;
    let didl = build_didl_lite(title, author, isolated.as_str(), mime_type, duration_secs)?;
    let args = format!(
        "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        escape_xml(isolated.as_str()),
        escape_xml(&didl)
    );
    av_action(device, "SetAVTransportURI", &args).await?;
    let mut seek_pending = false;
    if start_playing {
        av_action(device, "Play", "<InstanceID>0</InstanceID><Speed>1</Speed>").await?;
        if let Some(pos) = seek_secs
            && pos >= 1.0
        {
            match seek(device, pos).await {
                Ok(()) => {}
                Err(ReceiverError::SoapFault { .. }) => {
                    seek_pending = true;
                }
                Err(err) => return Err(err),
            }
        }
    } else if seek_secs.is_some_and(|pos| pos >= 1.0) {
        seek_pending = true;
    }
    Ok(LoadOutcome { seek_pending })
}

pub async fn play(device: &ReceiverDevice) -> Result<(), ReceiverError> {
    av_action(device, "Play", "<InstanceID>0</InstanceID><Speed>1</Speed>").await?;
    Ok(())
}

pub async fn pause(device: &ReceiverDevice) -> Result<(), ReceiverError> {
    av_action(device, "Pause", "<InstanceID>0</InstanceID>").await?;
    Ok(())
}

pub async fn stop(device: &ReceiverDevice) -> Result<(), ReceiverError> {
    av_action(device, "Stop", "<InstanceID>0</InstanceID>").await?;
    Ok(())
}

pub async fn seek(device: &ReceiverDevice, position_secs: f64) -> Result<(), ReceiverError> {
    let target = format_upnp_time(position_secs);
    let args = format!("<InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>{target}</Target>");
    av_action(device, "Seek", &args).await?;
    Ok(())
}

pub async fn poll_status(
    device: &ReceiverDevice,
    read_volume: bool,
) -> Result<ReceiverStatus, ReceiverError> {
    let transport_xml = av_action(device, "GetTransportInfo", "<InstanceID>0</InstanceID>").await?;
    let transport = parse_transport_state(&transport_xml)?;
    let pos_xml = av_action(device, "GetPositionInfo", "<InstanceID>0</InstanceID>").await?;
    let (position, duration, track_uri) = parse_position_info(&pos_xml)?;
    let (volume, muted) = if read_volume && device.rendering_control_url.is_some() {
        let vol = rc_action(
            device,
            "GetVolume",
            "<InstanceID>0</InstanceID><Channel>Master</Channel>",
        )
        .await
        .ok()
        .and_then(|xml| parse_volume(&xml).ok());
        let mute = rc_action(
            device,
            "GetMute",
            "<InstanceID>0</InstanceID><Channel>Master</Channel>",
        )
        .await
        .ok()
        .and_then(|xml| parse_mute(&xml).ok());
        (vol, mute)
    } else {
        (None, None)
    };
    Ok(ReceiverStatus {
        transport,
        position,
        duration,
        track_uri,
        volume,
        muted,
    })
}

pub async fn set_volume(device: &ReceiverDevice, volume: u8) -> Result<(), ReceiverError> {
    let level = volume.min(100);
    let args = format!(
        "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{level}</DesiredVolume>"
    );
    rc_action(device, "SetVolume", &args).await?;
    Ok(())
}

pub async fn set_mute(device: &ReceiverDevice, muted: bool) -> Result<(), ReceiverError> {
    let val = if muted { "1" } else { "0" };
    let args = format!(
        "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredMute>{val}</DesiredMute>"
    );
    rc_action(device, "SetMute", &args).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
