use url::Url;

use super::{
    ReceiverError, ReceiverTransportState, assert_stream_url_isolated, build_didl_lite,
    format_upnp_time, parse_device_description, parse_mute, parse_position_info, parse_soap_fault,
    parse_transport_state, parse_upnp_time, parse_volume, sanitize_receiver_url,
};

const SAMPLE_DESCRIPTION: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Living Room Speaker</friendlyName>
    <manufacturer>Acme Audio</manufacturer>
    <modelName>CastOne</modelName>
    <UDN>uuid:11111111-2222-3333-4444-555555555555</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:AVTransport</serviceId>
        <SCPDURL>/upnp/AVTransport.xml</SCPDURL>
        <controlURL>/upnp/control/AVTransport</controlURL>
        <eventSubURL>/upnp/event/AVTransport</eventSubURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <serviceId>urn:upnp-org:serviceId:RenderingControl</serviceId>
        <SCPDURL>/upnp/RenderingControl.xml</SCPDURL>
        <controlURL>/upnp/control/RenderingControl</controlURL>
        <eventSubURL>/upnp/event/RenderingControl</eventSubURL>
      </service>
    </serviceList>
  </device>
</root>"#;

#[test]
fn parses_upnp_mediarenderer_description_and_rejects_non_avtransport() {
    let base = Url::parse("http://127.0.0.1:8200/description.xml").unwrap();
    let dev = parse_device_description(&base, SAMPLE_DESCRIPTION, false).unwrap();
    assert_eq!(dev.id, "uuid:11111111-2222-3333-4444-555555555555");
    assert_eq!(dev.friendly_name, "Living Room Speaker");
    assert_eq!(dev.model_name, "CastOne");
    assert_eq!(
        dev.av_transport_url,
        "http://127.0.0.1:8200/upnp/control/AVTransport"
    );
    assert_eq!(
        dev.rendering_control_url.as_deref(),
        Some("http://127.0.0.1:8200/upnp/control/RenderingControl")
    );

    let no_av = r#"<root><device><friendlyName>Router</friendlyName><serviceList></serviceList></device></root>"#;
    let err = parse_device_description(&base, no_av, false).unwrap_err();
    assert!(matches!(err, ReceiverError::Unsupported(_)));
}

#[test]
fn rejects_cross_host_control_urls_and_credential_bearing_stream_urls() {
    let base = Url::parse("http://127.0.0.1:8200/description.xml").unwrap();
    let hijacked = r#"<root><device><friendlyName>Bad</friendlyName><serviceList><service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>http://192.168.1.99:9000/steal</controlURL>
    </service></serviceList></device></root>"#;
    assert!(matches!(
        parse_device_description(&base, hijacked, true),
        Err(ReceiverError::Unsupported(_))
    ));

    assert!(sanitize_receiver_url("http://user:pass@127.0.0.1:8200/desc.xml").is_err());
    assert!(sanitize_receiver_url("ftp://127.0.0.1/desc.xml").is_err());
    assert!(
        assert_stream_url_isolated("http://127.0.0.1:13378/public/session/s1/track/1?token=secret")
            .is_err()
    );
    assert!(assert_stream_url_isolated("http://127.0.0.1:13378/api/items/b1/file/f1").is_err());
    assert!(assert_stream_url_isolated("http://127.0.0.1:13378/public/session/s1/track/1").is_ok());
}

#[test]
fn builds_escaped_didl_and_parses_times_and_soap_responses() {
    let didl = build_didl_lite(
        "The Odyssey & Beyond",
        "Homer <Poet>",
        "http://127.0.0.1:13378/public/session/sess-1/track/1",
        "audio/mp4",
        3725.4,
    )
    .unwrap();
    assert!(didl.contains("The Odyssey &amp; Beyond"));
    assert!(didl.contains("Homer &lt;Poet&gt;"));
    assert!(didl.contains(r#"duration="1:02:05""#));
    assert!(!didl.contains("token"));

    assert_eq!(format_upnp_time(3661.8), "1:01:01");
    assert_eq!(parse_upnp_time("01:02:05.500"), Some(3725.5));
    assert_eq!(parse_upnp_time("NOT_IMPLEMENTED"), None);

    let pos_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:GetPositionInfoResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><Track>1</Track><TrackDuration>0:45:00</TrackDuration><TrackURI>http://127.0.0.1/t/1</TrackURI><RelTime>0:12:34</RelTime></u:GetPositionInfoResponse></s:Body></s:Envelope>"#;
    let (pos, dur, uri) = parse_position_info(pos_xml).unwrap();
    assert_eq!(pos, 754.0);
    assert_eq!(dur, 2700.0);
    assert_eq!(uri, "http://127.0.0.1/t/1");

    let tr_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:GetTransportInfoResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><CurrentTransportState>PAUSED_PLAYBACK</CurrentTransportState></u:GetTransportInfoResponse></s:Body></s:Envelope>"#;
    assert_eq!(
        parse_transport_state(tr_xml).unwrap(),
        ReceiverTransportState::Paused
    );

    let fault_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>701</errorCode><errorDescription>Transition not available</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#;
    assert_eq!(
        parse_soap_fault(fault_xml),
        Some(ReceiverError::SoapFault {
            code: "701".into(),
            description: "Transition not available".into(),
        })
    );

    let vol_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:GetVolumeResponse xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><CurrentVolume>64</CurrentVolume></u:GetVolumeResponse></s:Body></s:Envelope>"#;
    assert_eq!(parse_volume(vol_xml).unwrap(), 64);
    let mute_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:GetMuteResponse xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><CurrentMute>1</CurrentMute></u:GetMuteResponse></s:Body></s:Envelope>"#;
    assert!(parse_mute(mute_xml).unwrap());
}
