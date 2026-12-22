//! Shared Runtime API 1.49 (firmware 2ba237d).
use super::*;
use device_core::{RuntimeReply, RuntimeTransport};

pub async fn probe_runtime(
    link: &mut dyn RuntimeTransport,
    limit: Duration,
) -> Result<DeviceIdentity, DeviceError> {
    let description = checked(link.query(4, &[], limit).await?)?;
    if description.len() != 60
        || description[..4] != 1u32.to_le_bytes()
        || &description[4..12] != b"tinySpec"
        || &description[20..31] != b"tinyspec-c3"
        || description[56..60] != 2u32.to_le_bytes()
        || !description[44..56].iter().all(u8::is_ascii_hexdigit)
    {
        return Err(invalid("Endpoint is not a TinySpec Runtime"));
    }
    let info = checked(link.query(1, &[], limit).await?)?;
    if info.len() != 60 || info[..2] != [1, 2] {
        return Err(invalid("Invalid TinySpec Runtime information"));
    }
    let version = info[28..]
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or_default();
    Ok(DeviceIdentity {
        model: "TinySpec".into(),
        serial_number: Some(String::from_utf8(description[44..56].to_vec())?),
        firmware_version: Some(String::from_utf8(version.to_vec())?),
        protocol_version: 1,
    })
}

fn supports(bitmap: &[u8], command: u8) -> bool {
    bitmap
        .get(usize::from(command) / 8)
        .is_some_and(|byte| byte & (1 << (command % 8)) != 0)
}

pub async fn connect_runtime(
    mut link: Box<dyn RuntimeTransport>,
    limit: Duration,
) -> Result<Box<dyn DeviceSession>, DeviceError> {
    let identity = probe_runtime(link.as_mut(), limit).await?;
    let response = link.query(0x66, &[], limit).await?;
    let bitmap = if response.status == 5 {
        Vec::new()
    } else {
        let bitmap = checked(response)?;
        if bitmap.len() != 32 {
            return Err(invalid("Invalid Runtime capability bitmap"));
        }
        bitmap
    };
    let mut capabilities = link.capabilities().to_vec();
    if bitmap.is_empty() {
        // Old USB firmware recognizes only kinds 1–3. Wi-Fi has a legacy live endpoint.
        for (kind, capability) in [
            (4, Capability::Flicker),
            (5, Capability::Color),
            (6, Capability::Illuminance),
        ] {
            if capabilities.contains(&capability) {
                let reply = link.sensor(kind, limit).await?;
                if matches!(reply.status, 4 | 5 | 254) {
                    capabilities.retain(|&item| item != capability);
                }
            }
        }
    } else if !supports(&bitmap, 0x5e) {
        capabilities.clear();
    }
    // The command bitmap describes protocol support, not installed sensors.
    // Missing UV hardware otherwise keeps returning an empty cache (-6).
    if supports(&bitmap, 0x50) {
        if let Ok(reply) = link.query(0x50, &[], limit).await {
            if reply.status == 0 && uv_hardware_present(&reply.data) == Some(false) {
                capabilities.retain(|&item| item != Capability::Ultraviolet);
            }
        }
    }
    Ok(Box::new(RuntimeSession {
        identity,
        link,
        capabilities,
        bitmap,
    }))
}

fn uv_hardware_present(board: &[u8]) -> Option<bool> {
    if board.len() != 36 || board[..4] != 1u32.to_le_bytes() {
        return None;
    }
    match u32::from_le_bytes(board[32..36].try_into().ok()?) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub async fn open_ble_runtime_link(
    mut transport: Box<dyn Transport>,
    limit: Duration,
) -> Result<Box<dyn RuntimeTransport>, DeviceError> {
    let cached = transport.read(limit).await?;
    let sequence = cached.get(1).copied().unwrap_or(0);
    Ok(Box::new(BleRuntimeLink {
        transport,
        sequence,
    }))
}

pub async fn connect_ble_runtime(
    mut transport: Box<dyn Transport>,
    limit: Duration,
) -> Result<Box<dyn DeviceSession>, DeviceError> {
    let cached = transport.read(limit).await?;
    let sequence = cached.get(1).copied().unwrap_or(0);
    let mut link = BleRuntimeLink {
        transport,
        sequence,
    };
    // Old GATT firmware either rejects the capability query or ignores v3.
    match link.query(0x66, &[], limit).await {
        Ok(RuntimeReply { status: 0, data }) if data.len() == 32 => {
            connect_runtime(Box::new(link), limit).await
        }
        Ok(RuntimeReply { status: 5, .. }) | Err(_) => {
            TinySpecDriver.connect(link.transport, limit).await
        }
        _ => Err(invalid("Invalid BLE Runtime capability response")),
    }
}

struct BleRuntimeLink {
    transport: Box<dyn Transport>,
    sequence: u8,
}

impl RuntimeTransport for BleRuntimeLink {
    fn query<'a>(
        &'a mut self,
        command: u8,
        argument: &'a [u8],
        limit: Duration,
    ) -> DeviceTask<'a, RuntimeReply> {
        Box::pin(async move {
            timeout(limit, async {
                if argument.len() > 100 {
                    return Err(invalid("Runtime request too long"));
                }
                let token = self.sequence.wrapping_add(1);
                let mut data = Vec::new();
                let mut total = None;
                loop {
                    self.sequence = self.sequence.wrapping_add(1);
                    let [low, high] = (data.len() as u16).to_le_bytes();
                    let mut request = vec![3, self.sequence, command, low, high, token];
                    if data.is_empty() {
                        request.extend(argument);
                    }
                    let reply = read_reply(self.transport.as_mut(), &request, limit).await?;
                    if reply.len() < 12
                        || reply.len() > 212
                        || reply[5] != token
                        || reply[7] != 0
                        || reply[10..12] != [0, 0]
                    {
                        return Err(invalid("Invalid BLE Runtime response"));
                    }
                    let length = usize::from(u16::from_le_bytes([reply[8], reply[9]]));
                    if reply[6] != 0 {
                        if length != 0 || reply.len() != 12 {
                            return Err(invalid("Invalid BLE error response"));
                        }
                        return Ok(RuntimeReply {
                            status: reply[6],
                            data: Vec::new(),
                        });
                    }
                    let chunk = &reply[12..];
                    if length > RUNTIME_QUERY_MAX
                        || *total.get_or_insert(length) != length
                        || data.len() + chunk.len() > length
                        || (chunk.is_empty() && data.len() < length)
                    {
                        return Err(invalid("Invalid BLE Runtime snapshot length"));
                    }
                    data.extend_from_slice(chunk);
                    if data.len() == length {
                        return Ok(RuntimeReply { status: 0, data });
                    }
                }
            })
            .await?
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

    fn close(&mut self) -> DeviceTask<'_, ()> {
        self.transport.close()
    }
}

struct RuntimeSession {
    identity: DeviceIdentity,
    link: Box<dyn RuntimeTransport>,
    capabilities: Vec<Capability>,
    bitmap: Vec<u8>,
}

fn checked(reply: RuntimeReply) -> Result<Vec<u8>, DeviceError> {
    if reply.status != 0 {
        return Err(io::Error::other(format!("Runtime query rejected ({})", reply.status)).into());
    }
    Ok(reply.data)
}

fn sensor_frame(kind: u8, reply: RuntimeReply) -> Result<SensorFrame, DeviceError> {
    if reply.status == 7 {
        return Ok(Err(-6));
    }
    if (250..=255).contains(&reply.status) {
        return Ok(Err(reply.status as i8));
    }
    let data = checked(reply)?;
    if data.len() != 96 {
        return Err(invalid("Invalid Runtime sensor frame length"));
    }
    let mut words = [0u32; 24];
    for (word, bytes) in words.iter_mut().zip(data.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into()?);
    }
    if words[0] != u32::from(kind) || words[5] > 18 {
        return Err(invalid("Invalid Runtime sensor frame"));
    }
    Ok(Ok(words))
}

impl RuntimeSession {
    async fn command(
        &mut self,
        op: u8,
        data: &[u8],
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        checked(self.link.query(op, data, limit).await?)
    }
    async fn frame(&mut self, kind: u8, limit: Duration) -> Result<SensorFrame, DeviceError> {
        let response = if supports(&self.bitmap, 0x5e) {
            self.link.query(0x5e, &[kind], limit).await?
        } else {
            self.link.sensor(kind, limit).await?
        };
        sensor_frame(kind, response)
    }
    async fn waveform(&mut self, limit: Duration) -> Result<Option<FlickerWaveform>, DeviceError> {
        if !supports(&self.bitmap, 0x84) {
            return Ok(None);
        }
        let mut counts = Vec::new();
        let mut snapshot = None;
        loop {
            let mut arg = Vec::new();
            if let Some((timestamp, _)) = snapshot {
                arg.extend(u32::to_le_bytes(timestamp));
                arg.extend((counts.len() as u16).to_le_bytes());
            }
            let reply = self.link.query(0x84, &arg, limit).await?;
            if reply.status == 7 {
                return Ok(None);
            }
            let data = checked(reply)?;
            if data.len() < 102 || data.len() % 2 != 0 {
                return Err(invalid("Invalid Runtime waveform page"));
            }
            let timestamp = u32::from_le_bytes(data[4..8].try_into()?);
            let count = u32::from_le_bytes(data[96..100].try_into()?) as usize;
            if !(1..=512).contains(&count)
                || *snapshot.get_or_insert((timestamp, count)) != (timestamp, count)
                || counts.len() + (data.len() - 100) / 2 > count
            {
                return Err(invalid("Runtime waveform snapshot changed"));
            }
            counts.extend(
                data[100..]
                    .chunks_exact(2)
                    .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]])),
            );
            if counts.len() == count {
                return Ok(Some(FlickerWaveform {
                    timestamp_ms: timestamp,
                    counts,
                }));
            }
        }
    }
}

impl DeviceSession for RuntimeSession {
    fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }
    fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    fn acquire_spectrum(&mut self, limit: Duration) -> DeviceTask<'_, Option<SpectrumFrame>> {
        Box::pin(async move { spectrum_from_frame(self.frame(1, limit).await?) })
    }
    fn read_metric(
        &mut self,
        metric: Capability,
        limit: Duration,
    ) -> DeviceTask<'_, MetricReading> {
        Box::pin(async move {
            if !self.capabilities().contains(&metric) {
                return Ok(MetricReading::Unsupported);
            }
            let kind = match metric {
                Capability::Ultraviolet => 2,
                Capability::AmbientLight => 3,
                Capability::Flicker => 4,
                Capability::Color => 5,
                Capability::Illuminance => 6,
                Capability::Spectrum => return Ok(MetricReading::Unsupported),
            };
            decode_metric(kind, self.frame(kind, limit).await?)
        })
    }
    fn read_flicker_waveform(
        &mut self,
        limit: Duration,
    ) -> DeviceTask<'_, Option<FlickerWaveform>> {
        Box::pin(async move { timeout(limit, self.waveform(limit)).await? })
    }
    fn manage(&mut self, request: ManagementRequest, limit: Duration) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move { self.management(request, limit).await })
    }
    fn query_runtime(
        &mut self,
        query: RuntimeQuery,
        argument: Option<u8>,
        limit: Duration,
    ) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move {
            if matches!(query, RuntimeQuery::Infrared) && !supports(&self.bitmap, query as u8) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "High-speed IR query unavailable",
                )
                .into());
            }
            let argument: Vec<_> = argument.into_iter().collect();
            self.command(query as u8, &argument, limit).await
        })
    }
    fn request_sampling_window(
        &mut self,
        mask: u8,
        duration_100ms: u8,
        limit: Duration,
    ) -> DeviceTask<'_, ()> {
        Box::pin(async move {
            if mask == 0 || (mask & !0x1f) != 0 || duration_100ms > 50 {
                return Err(invalid("Invalid Runtime sampling window request"));
            }
            if !supports(&self.bitmap, 0x63) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Background sampling window unavailable",
                )
                .into());
            }
            let _ = self.command(0x63, &[mask, duration_100ms], limit).await?;
            Ok(())
        })
    }
    fn disconnect(mut self: Box<Self>) -> DeviceTask<'static, ()> {
        Box::pin(async move { self.link.close().await })
    }
}

mod management;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct MockGatt {
        replies: VecDeque<Vec<u8>>,
        requests: Vec<Vec<u8>>,
    }

    #[test]
    fn uv_hardware_detection_distinguishes_absent_present_and_unknown() {
        let mut board = vec![0; 36];
        board[..4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(uv_hardware_present(&board), Some(false));
        board[32..36].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(uv_hardware_present(&board), Some(true));
        board[32..36].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(uv_hardware_present(&board), None);
        assert_eq!(uv_hardware_present(&board[..32]), None);
        board[0] = 2;
        assert_eq!(uv_hardware_present(&board), None);
    }
    impl Transport for MockGatt {
        fn write<'a>(&'a mut self, bytes: &'a [u8], _: Duration) -> DeviceTask<'a, ()> {
            Box::pin(async move {
                self.requests.push(bytes.to_vec());
                Ok(())
            })
        }
        fn read(&mut self, _: Duration) -> DeviceTask<'_, Vec<u8>> {
            Box::pin(async move {
                self.replies
                    .pop_front()
                    .ok_or_else(|| invalid("Missing test response"))
            })
        }
        fn close(&mut self) -> DeviceTask<'_, ()> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn common_ble_command_accepts_empty_success_and_reassembles_snapshot() {
        fn response(seq: u8, op: u8, offset: u8, token: u8, size: u16, bytes: &[u8]) -> Vec<u8> {
            let mut response = vec![3, seq, op, offset, 0, token, 0, 0];
            response.extend(size.to_le_bytes());
            response.extend([0, 0]);
            response.extend(bytes);
            response
        }
        let payload = vec![42; 220];
        let mut link = BleRuntimeLink {
            transport: Box::new(MockGatt {
                requests: Vec::new(),
                replies: VecDeque::from([
                    response(1, 0x68, 0, 1, 0, &[]),
                    response(2, 0x84, 0, 2, 220, &payload[..200]),
                    response(3, 0x84, 200, 2, 220, &payload[200..]),
                ]),
            }),
            sequence: 0,
        };
        let empty = link
            .query(0x68, &[3], Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(empty.status, 0);
        assert!(empty.data.is_empty());
        let full = link.query(0x84, &[], Duration::from_secs(1)).await.unwrap();
        assert_eq!(full.data, payload);
    }
}
