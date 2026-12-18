//! Local HTTP Runtime queries and discovery for the official TinySpec App.
use device_core::{
    Capability, DeviceError, DeviceTask, RuntimeReply, RuntimeTransport, RUNTIME_QUERY_MAX,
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
            let data = self
                .body(
                    self.client
                        .post(format!("http://{}/api/query", self.host))
                        .header("Content-Type", "application/octet-stream")
                        .body(request),
                    limit,
                    RUNTIME_QUERY_MAX + 4,
                )
                .await?;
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
                .body(
                    self.client.get(format!("http://{}/api/live", self.host)),
                    limit,
                    65536,
                )
                .await?;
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
}
