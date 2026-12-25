//! TinySpec acquisition GATT v1. See docs/compatibility/tinyspec-ble.md.

use device_core::{
    Capability, DeviceDriver, DeviceError, DeviceIdentity, DeviceSession, DeviceTask,
    FlickerWaveform, ManagementRequest, MetricReading, MetricValue, RuntimeQuery, Spectrum,
    SpectrumFrame, SpectrumUnit, Transport, RUNTIME_QUERY_MAX,
};
use std::{io, time::Duration};
use tokio::time::{sleep, timeout};

pub const SERVICE_UUID: u128 = 0xc0ffee00_0054_494e_5953_504554530001;
pub const VALUE_UUID: u128 = 0xc0ffee00_0054_494e_5953_504554530002;
pub const UPDATE_UUID: u128 = 0xc0ffee00_0054_494e_5953_504554530004;
pub const IAP_SERVICE_UUID: u128 = 0xc0ffee54_494e_5953_5045_434941500001;
pub const IAP_VALUE_UUID: u128 = 0xc0ffee54_494e_5953_5045_434941500002;
pub const DRIVER_ID: &str = "tinyspec";
pub const SPECTRUM_SATURATED: u32 = 1;

// Effective bandwidths from color_rendering_measure in firmware dad802b.
// The broadband FY (560 nm) and NIR bands are not part of this model.
pub const VISIBLE_BANDS: [(u16, f64); 10] = [
    (407, 28.0),
    (424, 29.0),
    (450, 67.0 * 1.78),
    (473, 38.0),
    (516, 48.0),
    (546, 44.0),
    (596, 93.0 * 1.06),
    (636, 58.0),
    (687, 63.0),
    (748, 77.0),
];

const VERSION: u8 = 1;
const SPECTRUM: u8 = 1;
const POLL_INTERVAL: Duration = Duration::from_millis(5);

// Nominal channel centers and indexes from the firmware's RAW graph.
// NIR is carried at slot 3. The firmware graph omits VIS and unused slots.
const CHANNELS: [(u16, usize); 12] = [
    (407, 12),
    (424, 6),
    (450, 0),
    (473, 7),
    (516, 8),
    (546, 15),
    (560, 1),
    (596, 2),
    (636, 9),
    (687, 13),
    (748, 14),
    (855, 3),
];

mod runtime;
pub use runtime::{connect_ble_runtime, connect_runtime, open_ble_runtime_link, probe_runtime};

pub struct TinySpecDriver;

impl DeviceDriver for TinySpecDriver {
    fn id(&self) -> &'static str {
        DRIVER_ID
    }

    fn probe<'a>(
        &'a self,
        transport: &'a mut dyn Transport,
        limit: Duration,
    ) -> DeviceTask<'a, Option<DeviceIdentity>> {
        Box::pin(async move {
            identify(transport, limit).await?;
            Ok(Some(identity()))
        })
    }

    fn connect(
        &self,
        mut transport: Box<dyn Transport>,
        limit: Duration,
    ) -> DeviceTask<'_, Box<dyn DeviceSession>> {
        Box::pin(async move {
            let (sequence, first) = match identify(transport.as_mut(), limit).await {
                Ok(result) => result,
                Err(error) => {
                    let _ = transport.close().await;
                    return Err(error);
                }
            };
            let session: Box<dyn DeviceSession> = Box::new(Session {
                transport,
                identity: identity(),
                sequence,
                first,
            });
            Ok(session)
        })
    }
}

fn identity() -> DeviceIdentity {
    DeviceIdentity {
        model: "TinySpec".into(),
        serial_number: None,
        firmware_version: None,
        protocol_version: u32::from(VERSION),
    }
}

struct Session {
    transport: Box<dyn Transport>,
    identity: DeviceIdentity,
    sequence: u8,
    first: Option<SpectrumFrame>,
}

impl DeviceSession for Session {
    fn identity(&self) -> &DeviceIdentity {
        &self.identity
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

    fn acquire_spectrum(&mut self, limit: Duration) -> DeviceTask<'_, Option<SpectrumFrame>> {
        Box::pin(async move {
            if let Some(frame) = self.first.take() {
                return Ok(Some(frame));
            }
            self.sequence = self.sequence.wrapping_add(1);
            timeout(
                limit,
                exchange(self.transport.as_mut(), self.sequence, limit),
            )
            .await?
        })
    }

    fn read_metric(
        &mut self,
        metric: Capability,
        limit: Duration,
    ) -> DeviceTask<'_, MetricReading> {
        Box::pin(async move {
            let kind = match metric {
                Capability::Color => 5,
                Capability::Illuminance => 6,
                Capability::Ultraviolet => 2,
                Capability::AmbientLight => 3,
                Capability::Flicker => 4,
                Capability::Spectrum => return Ok(MetricReading::Unsupported),
            };
            self.sequence = self.sequence.wrapping_add(1);
            let request = [VERSION, self.sequence, kind, 0, 0];
            let frame =
                timeout(limit, read_frame(self.transport.as_mut(), request, limit)).await??;
            decode_metric(kind, frame)
        })
    }

    fn read_flicker_waveform(
        &mut self,
        limit: Duration,
    ) -> DeviceTask<'_, Option<FlickerWaveform>> {
        Box::pin(async move { timeout(limit, self.waveform(limit)).await? })
    }

    fn manage(&mut self, command: ManagementRequest, limit: Duration) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move {
            use ManagementRequest::*;
            self.sequence = self.sequence.wrapping_add(1);
            let mut packet = vec![2, self.sequence, 0, 0, 0];
            let (op, words) = match command {
                Capabilities => (0, None),
                ReadSettings => (1, None),
                SetField(field, value) => (2, Some((field, value))),
                SetPageOrder(order) => {
                    if !matches!(order.len(), 8 | 10) {
                        return Err(invalid("Invalid page order length"));
                    }
                    packet.extend(order);
                    (9, None)
                }
                ResetSettings => (3, None),
                ReadPower => (10, None),
                RecorderStatus => (4, None),
                ConfigureRecorder(interval, flush) => (5, Some((interval, flush))),
                ReadRecorder {
                    batch,
                    row,
                    second_half,
                } => {
                    packet[3] = if second_half { 4 } else { 0 };
                    (6, Some((batch, row)))
                }
                ReadRecorderFull { .. } => {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Full recorder page requires Runtime v3",
                    )
                    .into())
                }
                ReadPlantRecorder { .. } | StartPlantRecorder => {
                    return Err(invalid("PPFD recorder requires Runtime 1.54"))
                }
                PrepareRecorder => (7, None),
                StartRecorder => (8, None),
                RtcStatus | RtcTimezone(None) | RtcEnabled(None) => return Ok(Vec::new()),
                RtcSync { .. } | RtcConfigure { .. } | RtcTimezone(Some(_)) | RtcEnabled(Some(_)) => {
                    return Err(invalid("RTC unavailable"))
                }
                ReadWifiProfiles
                | ReadWifiStatus
                | WifiScan(_)
                | ForgetWifi
                | SaveWifiProfile { .. }
                | RemoveWifiProfile(_)
                | ConnectSavedWifi => {
                    return Err(invalid("Wi-Fi provisioning requires Runtime public commands"))
                }
                FlashControl { .. } => {
                    return Err(invalid("Flash measurement requires Runtime public commands"))
                }
                DisplayPreference { .. } | FlashPagePreference(_) | PageOrder(_) => {
                    return Err(invalid("Display preferences require Runtime public commands"))
                }
                HaMonitorStatus
                | HaMonitorConfigure(_)
                | HaMonitorSetArmed(_)
                | HaLiveStatus
                | HaLiveSet(_)
                | MqttStatus
                | MqttConfigure { .. }
                | MqttSetEnabled(_)
                | MqttSetMode { .. }
                | MqttReset
                | MqttDiagnostics
                | MqttSleepStatus
                | MqttSleepConfigure { .. }
                | ConnectionStatus
                | ConnectionSet { .. } => {
                    return Err(invalid("Home Assistant configuration requires Runtime public commands"))
                }
            };
            packet[2] = op;
            if let Some((first, second)) = words {
                packet.extend(first.to_le_bytes());
                packet.extend(second.to_le_bytes());
            }
            let response =
                timeout(limit, read_reply(self.transport.as_mut(), &packet, limit)).await??;
            if let Some(code) = reply_error(&response)? {
                let message = match code {
                    1 => "Invalid settings, record cursor, or start request",
                    2 => "Management operation unavailable",
                    3 => "Device settings could not be read or saved",
                    4 => "Unplug Type-C and use battery power to start recording",
                    5 => "Recorder operation failed or storage unavailable",
                    6 => "Keep the instrument on its Bluetooth page to make changes",
                    _ => "Unknown device management error",
                };
                return Err(io::Error::other(message).into());
            }
            Ok(response[8..].to_vec())
        })
    }

    fn query_runtime(
        &mut self,
        query: RuntimeQuery,
        argument: Option<u8>,
        limit: Duration,
    ) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move { timeout(limit, self.runtime_query(query, argument, limit)).await? })
    }

    fn disconnect(mut self: Box<Self>) -> DeviceTask<'static, ()> {
        Box::pin(async move { self.transport.close().await })
    }
}

impl Session {
    async fn runtime_query(
        &mut self,
        query: RuntimeQuery,
        argument: Option<u8>,
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        let mut bytes = Vec::new();
        let mut total = None;
        let token = self.sequence.wrapping_add(1);
        loop {
            self.sequence = self.sequence.wrapping_add(1);
            let [low, high] = (bytes.len() as u16).to_le_bytes();
            let mut request = vec![3, self.sequence, query as u8, low, high, token];
            if bytes.is_empty() {
                request.extend(argument);
            }
            let response = read_reply(self.transport.as_mut(), &request, limit).await?;
            if response.len() < 12
                || response[5] != token
                || response[7] != 0
                || response[10..12] != [0, 0]
            {
                return Err(invalid("Invalid Runtime query response"));
            }
            if response[6] != 0 {
                return Err(
                    io::Error::other(format!("Runtime query rejected ({})", response[6])).into(),
                );
            }
            let length = usize::from(u16::from_le_bytes([response[8], response[9]]));
            let chunk = &response[12..];
            if length == 0
                || length > RUNTIME_QUERY_MAX
                || *total.get_or_insert(length) != length
                || chunk.is_empty()
                || chunk.len() > 200
                || bytes.len() + chunk.len() > length
            {
                return Err(invalid("Invalid Runtime query snapshot length"));
            }
            bytes.extend_from_slice(chunk);
            if bytes.len() == length {
                return Ok(bytes);
            }
        }
    }

    async fn waveform(&mut self, limit: Duration) -> Result<Option<FlickerWaveform>, DeviceError> {
        let mut counts = Vec::new();
        let mut snapshot = None;
        loop {
            self.sequence = self.sequence.wrapping_add(1);
            let [low, high] = (counts.len() as u16).to_le_bytes();
            let request = [VERSION, self.sequence, 7, low, high];
            let bytes = read_reply(self.transport.as_mut(), &request, limit).await?;
            if let Some(code) = reply_error(&bytes)? {
                if counts.is_empty() && matches!(code, -6 | -2) {
                    return Ok(None);
                }
                return Err(io::Error::other(format!("TinySpec waveform error {code}")).into());
            }
            let (timestamp, total, chunk) = decode_waveform_chunk(&bytes)?;
            if snapshot.get_or_insert((timestamp, total)) != &(timestamp, total)
                || counts.len() + chunk.len() > total
            {
                return Err(invalid("BLE flicker waveform snapshot changed"));
            }
            counts.extend(chunk);
            if counts.len() == total {
                return Ok(Some(FlickerWaveform {
                    timestamp_ms: timestamp,
                    counts,
                }));
            }
        }
    }
}

fn decode_waveform_chunk(bytes: &[u8]) -> Result<(u32, usize, Vec<u16>), DeviceError> {
    if bytes.len() < 18 || bytes.len() > 216 || bytes.len() % 2 != 0 {
        return Err(invalid("Invalid BLE waveform chunk length"));
    }
    let timestamp = u32::from_le_bytes(bytes[8..12].try_into()?);
    let total = u32::from_le_bytes(bytes[12..16].try_into()?) as usize;
    if !(1..=512).contains(&total) {
        return Err(invalid("Invalid BLE waveform size"));
    }
    let counts = bytes[16..]
        .chunks_exact(2)
        .map(|raw| u16::from_le_bytes([raw[0], raw[1]]))
        .collect();
    Ok((timestamp, total, counts))
}

// A peripheral may retain its previous reply through disconnect. Seed the
// first sequence from its cached header so that reply cannot pass the echo check.
async fn identify(
    transport: &mut dyn Transport,
    limit: Duration,
) -> Result<(u8, Option<SpectrumFrame>), DeviceError> {
    timeout(limit, async {
        let cached = transport.read(limit).await?;
        let sequence = match cached.as_slice() {
            [VERSION, last, ..] => last.wrapping_add(1),
            _ => 1,
        };
        let first = exchange(transport, sequence, limit).await?;
        Ok((sequence, first))
    })
    .await?
}

async fn exchange(
    transport: &mut dyn Transport,
    sequence: u8,
    limit: Duration,
) -> Result<Option<SpectrumFrame>, DeviceError> {
    let request = [VERSION, sequence, SPECTRUM, 0, 0];
    spectrum_from_frame(read_frame(transport, request, limit).await?)
}

type SensorFrame = Result<[u32; 24], i8>;

async fn read_frame(
    transport: &mut dyn Transport,
    request: [u8; 5],
    limit: Duration,
) -> Result<SensorFrame, DeviceError> {
    let bytes = read_reply(transport, &request, limit).await?;
    parse_frame(&bytes, request)
}

async fn read_reply(
    transport: &mut dyn Transport,
    request: &[u8],
    limit: Duration,
) -> Result<Vec<u8>, DeviceError> {
    transport.write(request, limit).await?;
    loop {
        let bytes = transport.read(limit).await?;
        if bytes.starts_with(&request[..5]) {
            return Ok(bytes);
        }
        sleep(POLL_INTERVAL).await;
    }
}

fn reply_error(bytes: &[u8]) -> Result<Option<i8>, DeviceError> {
    if bytes.len() < 8 || bytes[6..8] != [0, 0] {
        return Err(invalid("Invalid BLE response header"));
    }
    let status = bytes[5] as i8;
    if status != 0 && bytes.len() != 8 {
        return Err(invalid("Invalid BLE error length"));
    }
    Ok((status != 0).then_some(status))
}

fn parse_frame(bytes: &[u8], request: [u8; 5]) -> Result<SensorFrame, DeviceError> {
    if let Some(status) = reply_error(bytes)? {
        return Ok(Err(status));
    }
    if bytes.len() != 104 {
        return Err(invalid("Invalid BLE sensor frame length"));
    }
    let mut words = [0; 24];
    for (word, raw) in words.iter_mut().zip(bytes[8..].chunks_exact(4)) {
        *word = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    }
    if words[0] != u32::from(request[2]) || words[5] > 18 {
        return Err(invalid("Unexpected BLE sensor or channel count"));
    }
    Ok(Ok(words))
}

fn invalid(message: &'static str) -> DeviceError {
    io::Error::new(io::ErrorKind::InvalidData, message).into()
}

/// Decode the raw reading prefix of the firmware 0x55 spectrum snapshot.
pub fn decode_spectrum_snapshot_raw(bytes: &[u8]) -> Result<SpectrumFrame, DeviceError> {
    if bytes.len() != 964 {
        return Err(invalid("Invalid instrument spectrum snapshot length"));
    }
    let mut words = [0; 24];
    for (word, raw) in words.iter_mut().zip(bytes[..96].chunks_exact(4)) {
        *word = u32::from_le_bytes(raw.try_into().unwrap());
    }
    if words[0] != 1 {
        return Err(invalid("Unexpected snapshot sensor kind"));
    }
    spectrum_from_frame(Ok(words))?.ok_or_else(|| invalid("Missing raw spectrum"))
}

fn spectrum_from_frame(frame: SensorFrame) -> Result<Option<SpectrumFrame>, DeviceError> {
    let words = match frame {
        Ok(words) if words[5] == 18 => words,
        Ok(_) => return Err(invalid("Unexpected spectral channel count")),
        Err(-6) => return Ok(None),
        Err(status) => {
            return Err(io::Error::other(format!("TinySpec sensor error {status}")).into())
        }
    };
    Ok(Some(SpectrumFrame {
        timestamp_ms: words[1],
        integration_us: words[2],
        gain_milli: words[3],
        flags: words[4],
        spectrum: Spectrum {
            wavelength_nm: CHANNELS.iter().map(|&(nm, _)| f64::from(nm)).collect(),
            values: CHANNELS
                .iter()
                .map(|&(_, index)| f64::from(words[6 + index]))
                .collect(),
            unit: SpectrumUnit::RawCounts,
        },
    }))
}

fn decode_metric(kind: u8, frame: SensorFrame) -> Result<MetricReading, DeviceError> {
    let words = match frame {
        Ok(words) => words,
        Err(code) => return Ok(MetricReading::SensorError(code)),
    };
    let flags = words[4];
    let saturated = flags & 1 != 0;
    let values = &words[6..6 + words[5] as usize];
    let scaled = |value| f64::from(value) / 1000.0;
    let value = match (kind, values) {
        (3, &[counts]) => MetricValue::AmbientLight {
            counts,
            integration_us: words[2],
            gain_milli: words[3],
        },
        (2, &[counts]) => MetricValue::Ultraviolet {
            counts,
            integration_us: words[2],
            gain_milli: words[3],
        },
        (6, &[lux]) => MetricValue::Illuminance {
            lux: (!saturated && lux != u32::MAX).then(|| scaled(lux)),
        },
        (4, &[legacy]) => MetricValue::Flicker {
            frequency_hz: None,
            modulation_percent: None,
            status: None,
            legacy_status: Some(legacy),
            sample_rate_hz: None,
            sample_count: None,
            window_us: None,
            peak_energy_percent: None,
        },
        (4, &[_, frequency, rate, samples, window, modulation, status, peak_energy, ..]) => {
            MetricValue::Flicker {
                frequency_hz: (!saturated
                    && status == 0
                    && frequency != 0
                    && frequency != u32::MAX)
                    .then(|| scaled(frequency)),
                modulation_percent: (!saturated && status == 0 && modulation <= 1000)
                    .then(|| f64::from(modulation) / 10.0),
                status: Some(status),
                legacy_status: None,
                sample_rate_hz: (rate != 0 && rate != u32::MAX).then(|| scaled(rate)),
                sample_count: (samples != 0 && samples != u32::MAX).then_some(samples),
                window_us: (window != 0 && window != u32::MAX).then_some(window),
                peak_energy_percent: (peak_energy <= 1000).then(|| f64::from(peak_energy) / 10.0),
            }
        }
        (5, &[x, y, cct, _, _, ..]) => {
            let field = |index| {
                if values.len() < 11 {
                    return None;
                }
                values
                    .get(index)
                    .copied()
                    .filter(|&value| value != u32::MAX)
            };
            let calibration_id = values
                .get(12)
                .copied()
                .filter(|id| *id != 0 && *id != u32::MAX);
            let valid_xy = !saturated && x > 0 && y > 0 && u64::from(x) + u64::from(y) <= 1_000_000;
            MetricValue::Color {
                cct_k: (valid_xy && cct != 0 && cct != u32::MAX).then_some(cct),
                xy: valid_xy.then(|| [f64::from(x) / 1e6, f64::from(y) / 1e6]),
                ra: values
                    .get(5)
                    .copied()
                    .filter(|raw| !saturated && *raw != u32::MAX)
                    .map(|raw| f64::from(raw as i32) / 1000.0),
                ra_direct: flags & 64 != 0,
                ra_diagnostic: flags & 16 != 0,
                calibration_id,
                tcs_lux: values
                    .get(11)
                    .copied()
                    .filter(|lux| !saturated && calibration_id.is_some() && *lux != u32::MAX)
                    .map(scaled),
                selected_counts: field(6),
                planck_distance_micro: field(7),
                reference_distance_micro: field(8),
                reference_k: field(9).filter(|&value| value != 0),
                diagnostic_status: field(10),
            }
        }
        _ => return Err(invalid("Unexpected BLE metric frame layout")),
    };
    Ok(MetricReading::Sample {
        timestamp_ms: words[1],
        flags,
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    const FRAME: &[u8] =
        include_bytes!("../../../../tests/fixtures/protocol/tinyspec-ble-spectrum-v1.bin");
    const REQUEST: [u8; 5] = [1, 42, 1, 0, 0];

    fn decode(
        bytes: &[u8],
        request: [u8; 5],
    ) -> Result<Option<Option<SpectrumFrame>>, DeviceError> {
        if bytes.starts_with(&request) {
            spectrum_from_frame(parse_frame(bytes, request)?).map(Some)
        } else {
            Ok(None)
        }
    }

    #[test]
    fn checks_echo_length_status_and_channel_map() {
        assert!(decode(FRAME, [1, 41, 1, 0, 0]).unwrap().is_none());
        assert!(decode(&FRAME[..103], REQUEST).is_err());
        let mut malformed = FRAME.to_vec();
        malformed[28] = 19;
        assert!(decode(&malformed, REQUEST).is_err());
        assert_eq!(
            decode(&[1, 42, 1, 0, 0, 250, 0, 0], REQUEST).unwrap(),
            Some(None)
        );
        assert!(decode(&[1, 42, 1, 0, 0, 254, 0, 0], REQUEST).is_err());

        let frame = decode(FRAME, REQUEST).unwrap().unwrap().unwrap();
        assert_eq!(frame.timestamp_ms, 0x01020304);
        assert_eq!(
            (frame.integration_us, frame.gain_milli, frame.flags),
            (50040, 4000, 1)
        );
        assert_eq!(
            frame.spectrum.wavelength_nm,
            [407., 424., 450., 473., 516., 546., 560., 596., 636., 687., 748., 855.]
        );
        assert_eq!(
            frame.spectrum.values,
            [112., 106., 100., 107., 108., 115., 101., 102., 109., 113., 114., 103.]
        );
    }

    fn metric_sample(kind: u8, flags: u32, values: &[u32]) -> MetricReading {
        let mut packet = [0u32; 24];
        packet[..6].copy_from_slice(&[kind.into(), 100, 50040, 3000, flags, values.len() as u32]);
        packet[6..6 + values.len()].copy_from_slice(values);
        let request = [VERSION, 2, kind, 0, 0];
        let mut bytes = request.to_vec();
        bytes.extend([0, 0, 0]);
        bytes.extend(packet.into_iter().flat_map(u32::to_le_bytes));
        decode_metric(kind, parse_frame(&bytes, request).unwrap()).unwrap()
    }

    #[test]
    fn metrics_preserve_units_validity_and_source_flags() {
        assert!(matches!(
            metric_sample(
                5,
                64,
                &[
                    312_700,
                    329_000,
                    6500,
                    0,
                    0,
                    (-2500i32) as u32,
                    0,
                    0,
                    0,
                    0,
                    0,
                    17500,
                    7
                ]
            ),
            MetricReading::Sample {
                value: MetricValue::Color {
                    cct_k: Some(6500),
                    xy: Some([0.3127, 0.329]),
                    ra: Some(-2.5),
                    ra_direct: true,
                    tcs_lux: Some(17.5),
                    selected_counts: Some(0),
                    reference_k: None,
                    diagnostic_status: Some(0),
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(5, 0, &[0, 0, 0, 0, 0, u32::MAX]),
            MetricReading::Sample {
                value: MetricValue::Color {
                    cct_k: None,
                    xy: None,
                    ra: None,
                    tcs_lux: None,
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(6, 0, &[0]),
            MetricReading::Sample {
                value: MetricValue::Illuminance { lux: Some(0.) },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(2, 1, &[42]),
            MetricReading::Sample {
                flags: 1,
                value: MetricValue::Ultraviolet {
                    counts: 42,
                    integration_us: 50040,
                    gain_milli: 3000
                },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(4, 0, &[0, 120100, 2000000, 512, 256000, 50, 0, 411]),
            MetricReading::Sample {
                value: MetricValue::Flicker {
                    frequency_hz: Some(120.1),
                    modulation_percent: Some(5.),
                    sample_rate_hz: Some(2000.),
                    sample_count: Some(512),
                    window_us: Some(256000),
                    peak_energy_percent: Some(41.1),
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(4, 0, &[0, 120100, 0, 512, 0, 50, 2, 0]),
            MetricReading::Sample {
                value: MetricValue::Flicker {
                    frequency_hz: None,
                    status: Some(2),
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            metric_sample(4, 0, &[0x28]),
            MetricReading::Sample {
                value: MetricValue::Flicker {
                    legacy_status: Some(0x28),
                    ..
                },
                ..
            }
        ));
        assert_eq!(
            decode_metric(2, Err(-2)).unwrap(),
            MetricReading::SensorError(-2)
        );
    }

    #[tokio::test]
    async fn waveform_reassembles_one_snapshot_with_offset_reads() {
        let chunk = |sequence, offset, samples: &[u16]| {
            let mut bytes = vec![1, sequence, 7, offset, 0, 0, 0, 0];
            bytes.extend(42u32.to_le_bytes());
            bytes.extend(3u32.to_le_bytes());
            bytes.extend(samples.iter().flat_map(|n| n.to_le_bytes()));
            bytes
        };
        let trace = Arc::new(Mutex::new(Trace::default()));
        let transport = ScriptedGatt {
            reads: [
                vec![1, 41, 1, 0, 0, 250, 0, 0],
                FRAME.to_vec(),
                chunk(43, 0, &[4, 5]),
                chunk(44, 2, &[6]),
            ]
            .into(),
            trace: trace.clone(),
        };
        let limit = Duration::from_secs(1);
        let mut session = TinySpecDriver
            .connect(Box::new(transport), limit)
            .await
            .unwrap();
        assert_eq!(
            session.read_flicker_waveform(limit).await.unwrap(),
            Some(FlickerWaveform {
                timestamp_ms: 42,
                counts: vec![4, 5, 6]
            })
        );
        assert_eq!(
            trace.lock().unwrap().writes,
            [REQUEST, [1, 43, 7, 0, 0], [1, 44, 7, 2, 0]]
        );
    }

    #[tokio::test]
    async fn shared_query_reassembles_chunks_and_checks_the_snapshot_token() {
        fn response(seq: u8, offset: u8, token: u8, data: &[u8]) -> Vec<u8> {
            let mut packet = vec![3, seq, 0x55, offset, 0, token, 0, 0, 3, 0, 0, 0];
            packet.extend_from_slice(data);
            packet
        }
        let limit = Duration::from_secs(1);
        for token in [43, 42] {
            let trace = Arc::new(Mutex::new(Trace::default()));
            let transport = ScriptedGatt {
                reads: [
                    vec![1, 41, 1, 0, 0, 250, 0, 0],
                    FRAME.to_vec(),
                    response(43, 0, 43, &[1, 2]),
                    response(44, 2, token, &[3]),
                ]
                .into(),
                trace: trace.clone(),
            };
            let mut session = TinySpecDriver
                .connect(Box::new(transport), limit)
                .await
                .unwrap();
            let result = session
                .query_runtime(RuntimeQuery::Spectrum, None, limit)
                .await;
            if token == 43 {
                assert_eq!(result.unwrap(), vec![1, 2, 3]);
                assert_eq!(
                    &trace.lock().unwrap().writes[1..],
                    [[3, 43, 0x55, 0, 0, 43], [3, 44, 0x55, 2, 0, 43]]
                );
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[derive(Default)]
    struct Trace {
        writes: Vec<Vec<u8>>,
        closes: usize,
    }

    struct ScriptedGatt {
        reads: VecDeque<Vec<u8>>,
        trace: Arc<Mutex<Trace>>,
    }

    impl Transport for ScriptedGatt {
        fn write<'a>(&'a mut self, bytes: &'a [u8], _: Duration) -> DeviceTask<'a, ()> {
            Box::pin(async move {
                self.trace.lock().unwrap().writes.push(bytes.to_vec());
                Ok(())
            })
        }

        fn read(&mut self, _: Duration) -> DeviceTask<'_, Vec<u8>> {
            Box::pin(async move {
                self.reads
                    .pop_front()
                    .ok_or_else(|| io::Error::other("Test link lost").into())
            })
        }

        fn close(&mut self) -> DeviceTask<'_, ()> {
            Box::pin(async move {
                self.trace.lock().unwrap().closes += 1;
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn reconnect_skips_previous_reply_and_reads_a_new_frame() {
        let limit = Duration::from_secs(1);
        let trace = Arc::new(Mutex::new(Trace::default()));
        let initial = ScriptedGatt {
            reads: [vec![1, 41, 1, 0, 0, 250, 0, 0], FRAME.to_vec()].into(),
            trace: trace.clone(),
        };
        let mut first = TinySpecDriver
            .connect(Box::new(initial), limit)
            .await
            .unwrap();
        assert_eq!(
            first
                .acquire_spectrum(limit)
                .await
                .unwrap()
                .unwrap()
                .timestamp_ms,
            0x01020304
        );
        first.disconnect().await.unwrap();

        let mut second_frame = FRAME.to_vec();
        second_frame[1] = 43;
        second_frame[12] = 5;
        let reconnected = ScriptedGatt {
            reads: [FRAME.to_vec(), FRAME.to_vec(), second_frame].into(),
            trace: trace.clone(),
        };
        let mut second = TinySpecDriver
            .connect(Box::new(reconnected), limit)
            .await
            .unwrap();
        assert_eq!(
            second
                .acquire_spectrum(limit)
                .await
                .unwrap()
                .unwrap()
                .timestamp_ms,
            0x01020305
        );
        assert!(second.acquire_spectrum(limit).await.is_err());
        second.disconnect().await.unwrap();

        let trace = trace.lock().unwrap();
        assert_eq!(trace.writes, [REQUEST, [1, 43, 1, 0, 0], [1, 44, 1, 0, 0]]);
        assert_eq!(trace.closes, 2);
    }
}
