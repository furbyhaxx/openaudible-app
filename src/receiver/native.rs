//! Native (Linux and Android) UPnP AV / DLNA SSDP discovery and HTTP/SOAP transport.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use url::Url;

use super::{
    DESCRIPTION_LIMIT, DiscoveryResult, ReceiverDevice, ReceiverError, SOAP_LIMIT,
    parse_device_description, parse_soap_fault, sanitize_receiver_url,
};

const SSDP_MULTICAST: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));
const SEARCH_TARGETS: [&str; 2] = [
    "urn:schemas-upnp-org:device:MediaRenderer:1",
    "urn:schemas-upnp-org:service:AVTransport:1",
];
const MAX_LOCATIONS: usize = 24;
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
});

pub(super) async fn discover() -> DiscoveryResult {
    let locations = discover_ssdp_locations(SSDP_MULTICAST, 1_500);
    let devices = resolve_locations(locations);
    DiscoveryResult {
        supported: true,
        devices,
    }
}

/// Discovers UPnP receivers by sending SSDP `M-SEARCH` directly to `target`.
/// Used in isolated lab and integration tests where multicast routing on loopback is bypassed.
pub fn discover_ssdp_at(target: SocketAddr, timeout_ms: u64) -> Vec<ReceiverDevice> {
    let locations = discover_ssdp_locations(target, timeout_ms);
    resolve_locations(locations)
}

fn discover_ssdp_locations(target: SocketAddr, timeout_ms: u64) -> Vec<String> {
    let bind_addr = match target.ip() {
        IpAddr::V4(v4) if v4.is_loopback() => "127.0.0.1:0",
        IpAddr::V6(_) => "[::]:0",
        _ => "0.0.0.0:0",
    };
    let Ok(socket) = UdpSocket::bind(bind_addr) else {
        return Vec::new();
    };
    if target.ip().is_multicast() {
        let _ = socket.set_multicast_loop_v4(true);
    }
    let _ = socket.set_read_timeout(Some(Duration::from_millis(120)));

    let host_header = match target {
        SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), v6.port()),
    };

    for st in SEARCH_TARGETS {
        let packet = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: {host_header}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
        );
        let _ = socket.send_to(packet.as_bytes(), target);
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(100));
    let mut locations = Vec::new();
    let mut seen = HashSet::new();
    let mut buf = [0u8; 4096];

    while Instant::now() < deadline && locations.len() < MAX_LOCATIONS {
        match socket.recv_from(&mut buf) {
            Ok((len, _)) => {
                if let Ok(text) = std::str::from_utf8(&buf[..len])
                    && let Some(loc) = extract_ssdp_location(text)
                    && seen.insert(loc.clone())
                {
                    locations.push(loc);
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    locations
}

fn extract_ssdp_location(packet: &str) -> Option<String> {
    for line in packet.lines() {
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("location") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn resolve_locations(locations: Vec<String>) -> Vec<ReceiverDevice> {
    let mut devices = Vec::new();
    let mut seen_ids = HashSet::new();
    for loc in locations {
        if let Ok(dev) = probe_url_sync(&loc, false)
            && seen_ids.insert(dev.id.clone())
        {
            devices.push(dev);
        }
    }
    devices
}

pub(super) async fn probe_url(
    raw_url: &str,
    manual: bool,
) -> Result<ReceiverDevice, ReceiverError> {
    probe_url_sync(raw_url, manual)
}

fn probe_url_sync(raw_url: &str, manual: bool) -> Result<ReceiverDevice, ReceiverError> {
    let url = sanitize_receiver_url(raw_url)?;
    let request = ureq::http::Request::builder()
        .method("GET")
        .uri(url.as_str())
        .body(())
        .map_err(|_| ReceiverError::InvalidUrl("Invalid receiver URL.".into()))?;
    let mut response = AGENT
        .run(request)
        .map_err(|err| ReceiverError::Network(format!("Could not reach receiver ({err}).")))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(ReceiverError::Network(format!(
            "Receiver returned HTTP {status} for its description."
        )));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(DESCRIPTION_LIMIT as u64)
        .read_to_vec()
        .map_err(|_| ReceiverError::Network("Could not read receiver description.".into()))?;
    let xml = String::from_utf8(bytes)
        .map_err(|_| ReceiverError::Parse("Receiver description is not valid UTF-8.".into()))?;
    parse_device_description(&url, &xml, manual)
}

pub(super) async fn send_soap_action(
    url: &Url,
    service_type: &str,
    action: &str,
    envelope: &str,
) -> Result<String, ReceiverError> {
    let soap_action = format!("\"{service_type}#{action}\"");
    let request = ureq::http::Request::builder()
        .method("POST")
        .uri(url.as_str())
        .header("content-type", "text/xml; charset=\"utf-8\"")
        .header("soapaction", &soap_action)
        .body(envelope.to_owned())
        .map_err(|_| ReceiverError::InvalidUrl("Invalid receiver control request.".into()))?;
    let mut response = AGENT
        .run(request)
        .map_err(|err| ReceiverError::Network(format!("Receiver connection failed: {err}")))?;
    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(SOAP_LIMIT as u64)
        .read_to_vec()
        .map_err(|_| ReceiverError::Network("Could not read receiver response.".into()))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| ReceiverError::Parse("Receiver response is not valid UTF-8.".into()))?;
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
