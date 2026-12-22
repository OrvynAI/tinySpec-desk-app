//! Local HTTP Runtime queries and discovery for the official TinySpec App.
use device_core::{
    Capability, DeviceError, DeviceTask, RuntimeQuery, RuntimeReply, RuntimeTransport,
    RUNTIME_QUERY_MAX,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    time::Duration,
};

pub struct WifiLink {
    client: reqwest::Client,
    host: SocketAddrV4,
}

impl WifiLink {
    pub fn new(client: reqwest::Client, host: Ipv4Addr) -> Self {
        Self::with_endpoint(client, SocketAddrV4::new(host, 80))
    }

    pub fn with_endpoint(client: reqwest::Client, host: SocketAddrV4) -> Self {
        Self { client, host }
    }

    pub fn client() -> Result<reqwest::Client, reqwest::Error> {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
    }

    async fn body(
        &self,
        request: reqwest::RequestBuilder,
        limit: Duration,
        max: usize,
    ) -> Result<Vec<u8>, DeviceError> {
        let mut response = request.timeout(limit).send().await?.error_for_status()?;
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > max - data.len() {
                return Err(io::Error::other("TinySpec HTTP response exceeds limit").into());
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    }
    async fn read_body(
        &self,
        request: reqwest::RequestBuilder,
        limit: Duration,
        max: usize,
    ) -> Result<Vec<u8>, DeviceError> {
        let retry = request.try_clone();
        match self.body(request, limit, max).await {
            Err(error)
                if error
                    .downcast_ref::<reqwest::Error>()
                    .is_some_and(|error| error.is_timeout() || error.is_connect()) =>
            {
                match retry {
                    Some(request) => self.body(request, limit, max).await,
                    None => Err(error),
                }
            }
            result => result,
        }
    }
}

// Only repeat idempotent Runtime queries when the HTTP exchange failed.
fn retryable_query(command: u8, argument: &[u8]) -> bool {
    match (command, argument) {
        (command, []) => [
            RuntimeQuery::Description,
            RuntimeQuery::RuntimeInfo,
            RuntimeQuery::CommandCapabilities,
            RuntimeQuery::Spectrum,
        ]
        .iter()
        .any(|query| *query as u8 == command),
        (command, [_]) => command == RuntimeQuery::SensorCache as u8,
        _ => false,
    }
}

#[derive(Deserialize)]
struct SavedNetworksResponse {
    networks: Vec<String>,
}

#[derive(Deserialize)]
struct PortalErrorMessage {
    message: Option<String>,
}

fn form_encode_ssid(ssid: &[u8]) -> String {
    let mut encoded = String::with_capacity(5 + ssid.len() * 3);
    encoded.push_str("ssid=");
    for &byte in ssid {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn parse_saved_networks(data: &[u8]) -> Result<Vec<Vec<u8>>, DeviceError> {
    let parsed: SavedNetworksResponse = serde_json::from_slice(data)?;
    if parsed.networks.len() > 3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid saved Wi-Fi network count",
        )
        .into());
    }
    let mut items = Vec::with_capacity(parsed.networks.len());
    for ssid in parsed.networks {
        let bytes = ssid.into_bytes();
        if bytes.is_empty() || bytes.len() > 32 || bytes.contains(&0) {
            return Err(
                io::Error::new(io::ErrorKind::InvalidData, "Invalid saved Wi-Fi SSID").into(),
            );
        }
        items.push(bytes);
    }
    Ok(items)
}

#[derive(Deserialize)]
struct Snapshot {
    frames: Vec<Frame>,
}

#[derive(Deserialize)]
struct Frame {
    kind: u8,
    error: i8,
    timestamp_ms: Option<u32>,
    integration_us: Option<u32>,
    gain_milli: Option<u32>,
    flags: Option<u32>,
    values: Option<Vec<u32>>,
}

fn map_wifi_error(error: DeviceError) -> DeviceError {
    if let Some(req_err) = error.downcast_ref::<reqwest::Error>() {
        if req_err.is_timeout() {
            return io::Error::new(io::ErrorKind::TimedOut, req_err.to_string()).into();
        }
        if req_err.is_connect() {
            return io::Error::new(io::ErrorKind::ConnectionRefused, req_err.to_string()).into();
        }
        if req_err.is_body() || (req_err.is_request() && !req_err.is_status()) {
            return io::Error::new(io::ErrorKind::ConnectionReset, req_err.to_string()).into();
        }
    }
    error
}

impl RuntimeTransport for WifiLink {
    fn query<'a>(
        &'a mut self,
        command: u8,
        argument: &'a [u8],
        limit: Duration,
    ) -> DeviceTask<'a, RuntimeReply> {
        Box::pin(async move {
            if argument.len() > 100 {
                return Err(io::Error::other("Runtime request exceeds 100 bytes").into());
            }
            let mut request = vec![command];
            request.extend(argument);
            let request = self
                .client
                .post(format!("http://{}/api/query", self.host))
                .header("Content-Type", "application/octet-stream")
                .body(request);
            let data = if retryable_query(command, argument) {
                self.read_body(request, limit, RUNTIME_QUERY_MAX + 4)
                    .await
                    .map_err(map_wifi_error)?
            } else {
                self.body(request, limit, RUNTIME_QUERY_MAX + 4)
                    .await
                    .map_err(map_wifi_error)?
            };
            if data.len() < 4 || data[0..2] != [3, command] || data[3] != 0 {
                return Err(io::Error::other("Invalid TinySpec HTTP query response").into());
            }
            Ok(RuntimeReply {
                status: data[2],
                data: data[4..].to_vec(),
            })
        })
    }

    fn sensor(&mut self, kind: u8, limit: Duration) -> DeviceTask<'_, RuntimeReply> {
        Box::pin(async move {
            let data = self
                .read_body(
                    self.client.get(format!("http://{}/api/live", self.host)),
                    limit,
                    65536,
                )
                .await
                .map_err(map_wifi_error)?;
            let snapshot: Snapshot = serde_json::from_slice(&data)?;
            let mut frames = snapshot
                .frames
                .into_iter()
                .filter(|frame| frame.kind == kind);
            let Some(frame) = frames.next() else {
                return Ok(RuntimeReply {
                    status: (-2i8) as u8,
                    data: vec![],
                });
            };
            if frames.next().is_some() {
                return Err(io::Error::other("Duplicate TinySpec sensor frame").into());
            }
            if frame.error != 0 {
                if !(-6..=-1).contains(&frame.error) {
                    return Err(io::Error::other("Invalid TinySpec sensor status").into());
                }
                return Ok(RuntimeReply {
                    status: frame.error as u8,
                    data: vec![],
                });
            }
            let (Some(timestamp), Some(integration), Some(gain), Some(flags), Some(values)) = (
                frame.timestamp_ms,
                frame.integration_us,
                frame.gain_milli,
                frame.flags,
                frame.values,
            ) else {
                return Err(io::Error::other("Incomplete TinySpec live frame").into());
            };
            if values.len() > 18 {
                return Err(io::Error::other("Invalid TinySpec live value count").into());
            }
            let mut words = vec![
                u32::from(kind),
                timestamp,
                integration,
                gain,
                flags,
                values.len() as u32,
            ];
            words.extend(values);
            words.resize(24, 0);
            Ok(RuntimeReply {
                status: 0,
                data: words.into_iter().flat_map(u32::to_le_bytes).collect(),
            })
        })
    }

    fn list_saved_wifi_http(&mut self, limit: Duration) -> DeviceTask<'_, Option<Vec<Vec<u8>>>> {
        Box::pin(async move {
            let response = self
                .client
                .get(format!("http://{}/api/wifi/saved", self.host))
                .timeout(limit)
                .send()
                .await
                .map_err(|err| map_wifi_error(err.into()))?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            let status = response.status();
            let bytes = response
                .bytes()
                .await
                .map_err(|err| map_wifi_error(err.into()))?;
            if !status.is_success() {
                if let Ok(err) = serde_json::from_slice::<PortalErrorMessage>(&bytes) {
                    if let Some(msg) = err.message {
                        return Err(io::Error::other(msg).into());
                    }
                }
                return Err(io::Error::other(format!("HTTP {}", status.as_u16())).into());
            }
            Ok(Some(parse_saved_networks(&bytes)?))
        })
    }

    fn delete_saved_wifi_http<'a>(
        &'a mut self,
        ssid: &'a [u8],
        limit: Duration,
    ) -> DeviceTask<'a, Option<Vec<Vec<u8>>>> {
        Box::pin(async move {
            let body = form_encode_ssid(ssid);
            let response = self
                .client
                .post(format!("http://{}/api/wifi/delete", self.host))
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body)
                .timeout(limit)
                .send()
                .await
                .map_err(|err| map_wifi_error(err.into()))?;
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            let status = response.status();
            let bytes = response
                .bytes()
                .await
                .map_err(|err| map_wifi_error(err.into()))?;
            if !status.is_success() {
                if let Ok(err) = serde_json::from_slice::<PortalErrorMessage>(&bytes) {
                    if let Some(msg) = err.message {
                        return Err(io::Error::other(msg).into());
                    }
                }
                return Err(io::Error::other(format!("HTTP {}", status.as_u16())).into());
            }
            Ok(Some(parse_saved_networks(&bytes)?))
        })
    }

    fn flash_page_preference(
        &mut self,
        value: Option<bool>,
        limit: Duration,
    ) -> DeviceTask<'_, Option<bool>> {
        Box::pin(async move {
            #[derive(Deserialize)]
            struct SettingsResponse {
                flash_page: Option<u8>,
            }
            let url = format!("http://{}/api/settings", self.host);
            let request = match value {
                Some(enabled) => self
                    .client
                    .post(format!("{url}/flash-page"))
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(if enabled { "enabled=1" } else { "enabled=0" }),
                None => self.client.get(url),
            };
            let data = self
                .body(request, limit, 8192)
                .await
                .map_err(map_wifi_error)?;
            let settings: SettingsResponse = serde_json::from_slice(&data)?;
            match settings.flash_page {
                Some(0) => Ok(Some(false)),
                Some(1) => Ok(Some(true)),
                None if value.is_none() => Ok(None),
                _ => Err(io::Error::other("Invalid flash page preference response").into()),
            }
        })
    }

    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Spectrum,
            Capability::Color,
            Capability::Illuminance,
            Capability::Ultraviolet,
            Capability::AmbientLight,
            Capability::Flicker,
        ]
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveredEndpoint {
    pub address: SocketAddrV4,
    pub serial: Option<String>,
}

fn ap_endpoint(ip: Ipv4Addr, netmask: Ipv4Addr) -> Option<SocketAddrV4> {
    let ap = Ipv4Addr::new(192, 168, 4, 1);
    let mask = u32::from(netmask);
    (ip != ap && ip.octets()[..3] == [192, 168, 4] && u32::from(ip) & mask == u32::from(ap) & mask)
        .then_some(SocketAddrV4::new(ap, 80))
}

/// Current Firmware advertises _tinyspec._tcp.local. on STA networks.
/// AP mode uses a fixed address and is probed only on its local subnet.
pub async fn candidates(duration: Duration) -> Result<Vec<DiscoveredEndpoint>, DeviceError> {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    let mut endpoints = BTreeMap::new();
    for interface in if_addrs::get_if_addrs()? {
        if !interface.is_oper_up() || interface.is_p2p() {
            continue;
        }
        let if_addrs::IfAddr::V4(addr) = interface.addr else {
            continue;
        };
        if let Some(endpoint) = ap_endpoint(addr.ip, addr.netmask) {
            endpoints.insert(endpoint, None);
        }
    }
    let daemon = ServiceDaemon::new()?;
    let receiver = daemon.browse("_tinyspec._tcp.local.")?;
    let _ = tokio::time::timeout(duration, async {
        while let Ok(event) = receiver.recv_async().await {
            if let ServiceEvent::ServiceResolved(service) = event {
                let Some(serial) = service.get_property_val_str("serial") else {
                    continue;
                };
                if serial.len() != 12
                    || !serial.bytes().all(|byte| byte.is_ascii_hexdigit())
                    || service.get_port() == 0
                {
                    continue;
                }
                for ip in service.get_addresses_v4() {
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() {
                        endpoints.insert(
                            SocketAddrV4::new(ip, service.get_port()),
                            Some(serial.to_ascii_uppercase()),
                        );
                    }
                }
            }
        }
    })
    .await;
    let _ = daemon.shutdown();
    Ok(endpoints
        .into_iter()
        .map(|(address, serial)| DiscoveredEndpoint { address, serial })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_only_applies_to_known_read_operations() {
        assert!(retryable_query(RuntimeQuery::Description as u8, &[]));
        assert!(retryable_query(RuntimeQuery::SensorCache as u8, &[1]));
        assert!(!retryable_query(RuntimeQuery::RemotePage as u8, &[0]));
        assert!(!retryable_query(RuntimeQuery::Settings as u8, &[1]));
    }

    #[test]
    fn only_probe_ap_on_its_associated_subnet() {
        let mask = Ipv4Addr::new(255, 255, 255, 0);
        assert_eq!(
            ap_endpoint(Ipv4Addr::new(192, 168, 4, 2), mask),
            Some(SocketAddrV4::new(Ipv4Addr::new(192, 168, 4, 1), 80))
        );
        assert_eq!(ap_endpoint(Ipv4Addr::new(192, 168, 0, 110), mask), None);
        assert_eq!(ap_endpoint(Ipv4Addr::new(192, 168, 4, 1), mask), None);
        assert_eq!(
            ap_endpoint(
                Ipv4Addr::new(192, 168, 4, 130),
                Ipv4Addr::new(255, 255, 255, 128)
            ),
            None
        );
    }

    #[test]
    fn encodes_saved_wifi_delete_form_and_parses_portal_list() {
        assert_eq!(form_encode_ssid(b"My Wi-Fi+5G"), "ssid=My%20Wi-Fi%2B5G");
        assert_eq!(
            form_encode_ssid("测试网".as_bytes()),
            "ssid=%E6%B5%8B%E8%AF%95%E7%BD%91"
        );
        let parsed = parse_saved_networks(br#"{"networks":["Home","Office 2.4G"]}"#).unwrap();
        assert_eq!(parsed, vec![b"Home".to_vec(), b"Office 2.4G".to_vec()]);
        assert!(parse_saved_networks(br#"{"networks":["a","b","c","d"]}"#).is_err());
    }
}
