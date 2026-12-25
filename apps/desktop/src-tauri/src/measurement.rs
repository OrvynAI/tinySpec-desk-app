use device_core::{DriverRegistry, RuntimeTransport};
use measurement_service::LiveMeasurement;
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddrV4,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, State};
use tinyspec_transports::{usb, wifi};
use tokio::sync::Mutex;

#[cfg(any(target_os = "macos", target_os = "windows"))]
use {
    tinyspec_driver::{DRIVER_ID, IAP_SERVICE_UUID, SERVICE_UUID, VALUE_UUID},
    tinyspec_transports::ble::BleScan,
};

pub type MeasurementState = Mutex<DesktopMeasurement>;

pub struct DesktopMeasurement {
    live: LiveMeasurement,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    ble_scan: Option<BleScan>,
    discovered: Vec<DeviceCandidate>,
    connected_id: Option<String>,
    connected_serial: Option<String>,
    ir_high_speed_supported: Option<bool>,
    ir_legacy_window_at: Option<Instant>,
    ir_detector: measurement_service::IrDetector,
    ir_last_timestamp: Option<u32>,
    ir_last_frame_at: Option<Instant>,
    ir_last_reading: Option<measurement_service::IrReading>,
    glass_reference: Option<measurement_service::GlassSample>,
    glass_latest: Option<(measurement_service::GlassSample, Instant)>,
}

impl Default for DesktopMeasurement {
    fn default() -> Self {
        Self {
            live: LiveMeasurement::default(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            ble_scan: None,
            discovered: Vec::new(),
            connected_id: None,
            connected_serial: None,
            ir_high_speed_supported: None,
            ir_legacy_window_at: None,
            ir_detector: measurement_service::IrDetector::new(64, 3, 12),
            ir_last_timestamp: None,
            ir_last_frame_at: None,
            ir_last_reading: None,
            glass_reference: None,
            glass_latest: None,
        }
    }
}

pub const CONNECTION_LOST_EVENT: &str = "instrument-connection-lost";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionLostEvent {
    pub reason: &'static str,
    pub message: String,
}

impl DesktopMeasurement {
    pub fn is_connected(&self) -> bool {
        self.live.is_connected()
    }

    pub fn connected_usb_path(&self) -> Option<&str> {
        self.live
            .is_connected()
            .then(|| self.connected_id.as_deref()?.strip_prefix("usb:"))
            .flatten()
    }

    pub async fn disconnect(&mut self) -> Result<(), device_core::DeviceError> {
        self.connected_id = None;
        self.connected_serial = None;
        self.ir_high_speed_supported = None;
        self.ir_legacy_window_at = None;
        self.ir_detector.reset();
        self.ir_last_timestamp = None;
        self.ir_last_frame_at = None;
        self.ir_last_reading = None;
        self.glass_reference = None;
        self.glass_latest = None;
        self.live.disconnect().await
    }

    pub async fn disconnect_and_notify(&mut self, app: &AppHandle, reason: &'static str, message: String) {
        let was_connected = self.connected_id.is_some() || self.live.is_connected();
        let _ = self.disconnect().await;
        if was_connected {
            let _ = app.emit(
                CONNECTION_LOST_EVENT,
                ConnectionLostEvent { reason, message },
            );
        }
    }

    pub async fn handle_session_error(
        &mut self,
        app: &AppHandle,
        error: device_core::DeviceError,
    ) -> String {
        let message = error.to_string();
        if device_core::is_remote_revoked_error(error.as_ref()) {
            self.disconnect_and_notify(app, "revoked", message.clone())
                .await;
        } else if device_core::is_link_lost_error(error.as_ref()) {
            self.disconnect_and_notify(app, "lost", message.clone())
                .await;
        }
        message
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub fn take_ble_scan(&mut self) -> Option<BleScan> {
        self.ble_scan.take()
    }

    pub async fn query_runtime(
        &mut self,
        query: device_core::RuntimeQuery,
        argument: Option<u8>,
        timeout: Duration,
    ) -> Result<Vec<u8>, device_core::DeviceError> {
        self.live.query_runtime(query, argument, timeout).await
    }

    pub async fn request_sampling_window(
        &mut self,
        mask: u8,
        duration_100ms: u8,
        timeout: Duration,
    ) -> Result<(), device_core::DeviceError> {
        self.live
            .request_sampling_window(mask, duration_100ms, timeout)
            .await
    }
}

#[derive(Clone, Serialize)]
pub struct DeviceCandidate {
    id: String,
    name: String,
    transport: &'static str,
    serial: Option<String>,
}

#[derive(Serialize)]
pub struct ScanResult {
    devices: Vec<DeviceCandidate>,
    errors: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedDevice {
    model: String,
    serial_number: Option<String>,
    firmware_version: Option<String>,
    protocol_version: u32,
    transport: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSpectrum {
    timestamp_ms: u32,
    integration_us: u32,
    gain_milli: u32,
    flags: u32,
    wavelength_nm: Vec<f64>,
    counts: Vec<f64>,
    relative_spectrum: Option<RelativeSpectrum>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RelativeSpectrum {
    algorithm: &'static str,
    model_id: Option<u32>,
    calibration_id: Option<u32>,
    points: Vec<(u16, f64)>,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn discover() -> Result<(BleScan, Vec<DeviceCandidate>), String> {
    let (scan, advertisements) = BleScan::discover(Duration::from_secs(5))
        .await
        .map_err(|error| error.to_string())?;
    let mut candidates: Vec<_> = advertisements
        .into_iter()
        .filter_map(|adv| {
            let name_match = adv
                .name
                .as_deref()
                .is_some_and(|name| name.to_ascii_lowercase().starts_with("tinyspec"));
            let service_match = adv
                .services
                .iter()
                .any(|uuid| uuid.as_u128() == SERVICE_UUID);
            let iap_only = !service_match
                && (adv
                    .services
                    .iter()
                    .any(|uuid| uuid.as_u128() == IAP_SERVICE_UUID)
                    || adv
                        .name
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case("tinyspec-iap")));
            (!iap_only && (name_match || service_match)).then(|| DeviceCandidate {
                id: format!("ble:{}", adv.id),
                name: adv.name.unwrap_or_else(|| "TinySpec".into()),
                transport: "BLE",
                serial: None,
            })
        })
        .collect();
    candidates.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((scan, candidates))
}

async fn scan_usb() -> Result<Vec<DeviceCandidate>, String> {
    let paths = usb::candidates().map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    for path in paths {
        let opened = tokio::task::spawn_blocking({
            let path = path.clone();
            move || usb::UsbLink::open(&path)
        })
        .await
        .map_err(|error| error.to_string())?;
        let Ok(mut link) = opened else { continue };
        if let Ok(identity) =
            tinyspec_driver::probe_runtime(&mut link, Duration::from_secs(1)).await
        {
            found.push(DeviceCandidate {
                id: format!("usb:{path}"),
                name: identity.model,
                transport: "USB",
                serial: identity.serial_number,
            });
        }
    }
    Ok(found)
}

async fn scan_wifi() -> Result<Vec<DeviceCandidate>, String> {
    let hosts = wifi::candidates(Duration::from_secs(4))
        .await
        .map_err(|error| error.to_string())?;
    let client = wifi::WifiLink::client().map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    for batch in hosts.chunks(40) {
        let mut tasks = tokio::task::JoinSet::new();
        for endpoint in batch.iter().cloned() {
            let client = client.clone();
            tasks.spawn(async move {
                // STA advertises its identity over DNS-SD. Probing it over
                // HTTP during discovery would keep Wi-Fi awake after disconnect.
                // The connection path verifies the advertised serial.
                let serial = match endpoint.serial {
                    Some(serial) => Some(serial),
                    None => {
                        let mut link = wifi::WifiLink::with_endpoint(client, endpoint.address);
                        tinyspec_driver::probe_runtime(&mut link, Duration::from_secs(2))
                            .await
                            .ok()?
                            .serial_number
                    }
                };
                Some(DeviceCandidate {
                    id: format!("wifi:{}", endpoint.address),
                    name: "TinySpec".into(),
                    transport: "Wi-Fi",
                    serial,
                })
            });
        }
        while let Some(result) = tasks.join_next().await {
            if let Ok(Some(candidate)) = result {
                found.push(candidate);
            }
        }
    }
    Ok(found)
}

#[tauri::command]
pub async fn scan_tinyspec(state: State<'_, MeasurementState>) -> Result<ScanResult, String> {
    let mut state = state.lock().await;
    if state.live.is_connected() {
        return Err("Disconnect the current instrument before scanning".into());
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let (usb, wifi, ble) = tokio::join!(scan_usb(), scan_wifi(), discover());
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (usb, wifi) = tokio::join!(scan_usb(), scan_wifi());

    let mut candidates = Vec::new();
    let mut errors = Vec::new();
    let mut successful = 0;
    for (name, result) in [("USB", usb), ("Wi-Fi", wifi)] {
        match result {
            Ok(found) => {
                successful += 1;
                candidates.extend(found);
            }
            Err(error) => errors.push(format!("{name}: {error}")),
        }
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        state.ble_scan = None;
        match ble {
            Ok((scan, found)) => {
                successful += 1;
                state.ble_scan = Some(scan);
                candidates.extend(found);
            }
            Err(error) => errors.push(format!("BLE: {error}")),
        }
    }
    if successful == 0 {
        return Err(errors.join("; "));
    }
    candidates.sort_by(|a, b| a.id.cmp(&b.id));
    state.discovered = candidates.clone();
    Ok(ScanResult {
        devices: candidates,
        errors,
    })
}

#[tauri::command]
pub async fn connect_tinyspec(
    id: String,
    state: State<'_, MeasurementState>,
    drivers: State<'_, DriverRegistry>,
) -> Result<ConnectedDevice, String> {
    let mut state = state.lock().await;
    if state.live.is_connected() {
        return Err("Disconnect the current instrument before connecting".into());
    }
    let candidate = state
        .discovered
        .iter()
        .find(|candidate| candidate.id == id)
        .cloned()
        .ok_or("Device is no longer in the scan results")?;
    let (kind, endpoint) = id.split_once(':').ok_or("Invalid device endpoint")?;
    let limit = Duration::from_secs(3);
    let session = match kind {
        "usb" | "wifi" => {
            let link: Box<dyn RuntimeTransport> = if kind == "usb" {
                let path = endpoint.to_string();
                Box::new(
                    tokio::task::spawn_blocking(move || usb::UsbLink::open(&path))
                        .await
                        .map_err(|error| error.to_string())?
                        .map_err(|error| error.to_string())?,
                )
            } else {
                let host: SocketAddrV4 = endpoint.parse().map_err(|_| "Invalid IPv4 endpoint")?;
                Box::new(wifi::WifiLink::with_endpoint(
                    wifi::WifiLink::client().map_err(|e| e.to_string())?,
                    host,
                ))
            };
            tinyspec_driver::connect_runtime(link, limit)
                .await
                .map_err(|e| e.to_string())?
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        "ble" => {
            let _driver = drivers
                .get(DRIVER_ID)
                .ok_or("TinySpec driver unavailable")?;
            let scan = match state.ble_scan.take() {
                Some(scan) => scan,
                None => discover().await?.0,
            };
            let link = scan
                .open(endpoint, SERVICE_UUID, VALUE_UUID)
                .await
                .map_err(|e| e.to_string())?;
            tinyspec_driver::connect_ble_runtime(Box::new(link), limit)
                .await
                .map_err(|e| e.to_string())?
        }
        _ => return Err("Unknown transport".into()),
    };
    let identity = session.identity();
    if candidate.serial.is_some() && candidate.serial != identity.serial_number {
        let _ = session.disconnect().await;
        return Err("Device identity changed since scanning".into());
    }
    let info = ConnectedDevice {
        model: identity.model.clone(),
        serial_number: identity.serial_number.clone(),
        firmware_version: identity.firmware_version.clone(),
        protocol_version: identity.protocol_version,
        transport: candidate.transport,
    };
    state.connected_serial = info.serial_number.clone();
    state.live.start(session);
    state.connected_id = Some(id);
    Ok(info)
}

fn decode_live_spectrum_snapshot(bytes: &[u8]) -> Result<LiveSpectrum, String> {
    let frame = tinyspec_driver::decode_spectrum_snapshot_raw(bytes)
        .map_err(|error| error.to_string())?;
    let word = |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let coherent = word(96) == frame.timestamp_ms
        && word(116) == frame.integration_us
        && word(120) == frame.gain_milli;
    let valid = coherent
        && word(104) != 0
        && ((frame.flags | word(100)) & tinyspec_driver::SPECTRUM_SATURATED) == 0;
    let relative_spectrum = valid.then(|| RelativeSpectrum {
        algorithm: "tinyspec-firmware-spd",
        model_id: Some(word(112)),
        calibration_id: Some(word(108)),
        points: (0..401)
            .map(|i| {
                let offset = 160 + i * 2;
                let value = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
                (380 + i as u16, f64::from(value) / 65535.0)
            })
            .collect(),
    });
    Ok(LiveSpectrum {
        timestamp_ms: frame.timestamp_ms,
        integration_us: frame.integration_us,
        gain_milli: frame.gain_milli,
        flags: frame.flags,
        wavelength_nm: frame.spectrum.wavelength_nm,
        counts: frame.spectrum.values,
        relative_spectrum,
    })
}

#[tauri::command]
pub async fn read_live_spectrum(
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<Option<LiveSpectrum>, String> {
    let mut state = state.lock().await;
    let limit = Duration::from_secs(3);
    match state
        .live
        .query_runtime(device_core::RuntimeQuery::Spectrum, None, limit)
        .await
    {
        Ok(bytes) => return decode_live_spectrum_snapshot(&bytes).map(Some),
        Err(error)
            if device_core::is_remote_revoked_error(error.as_ref())
                || device_core::is_link_lost_error(error.as_ref()) =>
        {
            return Err(state.handle_session_error(&app, error).await);
        }
        Err(_) => {}
    }
    // Older firmware can still supply raw sensor counts.
    match state.live.poll(Duration::from_secs(2)).await {
        Ok(frame) => Ok(frame.map(|frame| LiveSpectrum {
            timestamp_ms: frame.timestamp_ms,
            integration_us: frame.integration_us,
            gain_milli: frame.gain_milli,
            flags: frame.flags,
            wavelength_nm: frame.spectrum.wavelength_nm,
            counts: frame.spectrum.values,
            relative_spectrum: None,
        })),
        Err(error) => Err(state.handle_session_error(&app, error).await),
    }
}

#[cfg(test)]
mod live_spectrum_tests {
    use super::decode_live_spectrum_snapshot;

    #[test]
    fn reads_firmware_bins_and_rejects_incoherent_or_invalid_spectrum() {
        let mut bytes = [0u8; 964];
        for (offset, value) in [
            (0, 1u32), (4, 123), (8, 50040), (12, 4000), (20, 18),
            (96, 123), (104, 1), (108, 20261123), (112, 2026120109),
            (116, 50040), (120, 4000),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[160..162].copy_from_slice(&65535u16.to_le_bytes());
        bytes[960..962].copy_from_slice(&32768u16.to_le_bytes());
        let frame = decode_live_spectrum_snapshot(&bytes).unwrap();
        let spd = frame.relative_spectrum.unwrap();
        assert_eq!(frame.timestamp_ms, 123);
        assert_eq!(frame.counts.len(), 12);
        assert_eq!(spd.points.len(), 401);
        assert_eq!(spd.points[0], (380, 1.0));
        assert_eq!(spd.points[400], (780, 32768.0 / 65535.0));
        assert_eq!(spd.model_id, Some(2026120109));
        bytes[96] = 124;
        assert!(decode_live_spectrum_snapshot(&bytes).unwrap().relative_spectrum.is_none());
        bytes[96] = 123;
        bytes[104] = 0;
        assert!(decode_live_spectrum_snapshot(&bytes).unwrap().relative_spectrum.is_none());
        assert!(decode_live_spectrum_snapshot(&bytes[..963]).is_err());
    }
}

#[tauri::command]
pub async fn disconnect_tinyspec(state: State<'_, MeasurementState>) -> Result<(), String> {
    state
        .lock()
        .await
        .disconnect()
        .await
        .map_err(|error| error.to_string())
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MetricKind {
    Color,
    Illuminance,
    Ultraviolet,
    AmbientLight,
    Flicker,
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MetricData {
    Color {
        cct_k: Option<u32>,
        xy: Option<[f64; 2]>,
        ra: Option<f64>,
        ra_direct: bool,
        ra_diagnostic: bool,
        calibration_id: Option<u32>,
        tcs_lux: Option<f64>,
        selected_counts: Option<u32>,
        planck_distance_micro: Option<u32>,
        reference_distance_micro: Option<u32>,
        reference_k: Option<u32>,
        diagnostic_status: Option<u32>,
    },
    Illuminance {
        lux: Option<f64>,
    },
    AmbientLight {
        counts: u32,
        integration_us: u32,
        gain_milli: u32,
    },
    Ultraviolet {
        counts: u32,
        integration_us: u32,
        gain_milli: u32,
        equivalent_counts: Option<u32>,
        daylight_uvi: Option<f64>,
    },
    Flicker {
        frequency_hz: Option<f64>,
        modulation_percent: Option<f64>,
        status: Option<u32>,
        legacy_status: Option<u32>,
        sample_rate_hz: Option<f64>,
        sample_count: Option<u32>,
        window_us: Option<u32>,
        peak_energy_percent: Option<f64>,
    },
}

#[derive(Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LiveMetric {
    Sample {
        timestamp_ms: u32,
        flags: u32,
        data: MetricData,
    },
    SensorError {
        code: i8,
    },
    Unsupported,
}

#[tauri::command]
pub async fn read_live_metric(
    kind: MetricKind,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<LiveMetric, String> {
    use device_core::{Capability, MetricReading, MetricValue};
    let capability = match kind {
        MetricKind::Color => Capability::Color,
        MetricKind::Illuminance => Capability::Illuminance,
        MetricKind::AmbientLight => Capability::AmbientLight,
        MetricKind::Ultraviolet => Capability::Ultraviolet,
        MetricKind::Flicker => Capability::Flicker,
    };
    let mut guard = state.lock().await;
    let reading = match guard
        .live
        .poll_metric(capability, Duration::from_secs(2))
        .await
    {
        Ok(reading) => reading,
        Err(error) => return Err(guard.handle_session_error(&app, error).await),
    };
    Ok(match reading {
        MetricReading::Unsupported => LiveMetric::Unsupported,
        MetricReading::SensorError(code) => LiveMetric::SensorError { code },
        MetricReading::Sample {
            timestamp_ms,
            flags,
            value,
        } => LiveMetric::Sample {
            timestamp_ms,
            flags,
            data: match value {
                MetricValue::Color {
                    cct_k,
                    xy,
                    ra,
                    ra_direct,
                    ra_diagnostic,
                    calibration_id,
                    tcs_lux,
                    selected_counts,
                    planck_distance_micro,
                    reference_distance_micro,
                    reference_k,
                    diagnostic_status,
                } => MetricData::Color {
                    cct_k,
                    xy,
                    ra,
                    ra_direct,
                    ra_diagnostic,
                    calibration_id,
                    tcs_lux,
                    selected_counts,
                    planck_distance_micro,
                    reference_distance_micro,
                    reference_k,
                    diagnostic_status,
                },
                MetricValue::AmbientLight {
                    counts,
                    integration_us,
                    gain_milli,
                } => MetricData::AmbientLight {
                    counts,
                    integration_us,
                    gain_milli,
                },
                MetricValue::Illuminance { lux } => MetricData::Illuminance { lux },
                MetricValue::Ultraviolet {
                    counts,
                    integration_us,
                    gain_milli,
                } => {
                    let estimated = (flags & tinyspec_driver::SPECTRUM_SATURATED == 0)
                        .then(|| {
                            measurement_service::estimate_daylight_uv(
                                counts,
                                gain_milli,
                                integration_us,
                            )
                        })
                        .flatten();
                    MetricData::Ultraviolet {
                        counts,
                        integration_us,
                        gain_milli,
                        equivalent_counts: estimated.and_then(|(equivalent, _)| equivalent),
                        daylight_uvi: estimated
                            .map(|(_, tenths)| f64::from(tenths) / 10.0),
                    }
                }
                MetricValue::Flicker {
                    frequency_hz,
                    modulation_percent,
                    status,
                    legacy_status,
                    sample_rate_hz,
                    sample_count,
                    window_us,
                    peak_energy_percent,
                } => MetricData::Flicker {
                    frequency_hz,
                    modulation_percent,
                    status,
                    legacy_status,
                    sample_rate_hz,
                    sample_count,
                    window_us,
                    peak_energy_percent,
                },
            },
        },
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveWaveform {
    timestamp_ms: u32,
    counts: Vec<u16>,
}

#[tauri::command]
pub async fn read_flicker_waveform(
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<Option<LiveWaveform>, String> {
    let mut guard = state.lock().await;
    match guard.live.flicker_waveform(Duration::from_secs(3)).await {
        Ok(item) => Ok(item.map(|frame| LiveWaveform {
            timestamp_ms: frame.timestamp_ms,
            counts: frame.counts,
        })),
        Err(error) => Err(guard.handle_session_error(&app, error).await),
    }
}

#[derive(serde::Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ManagementAction {
    Capabilities,
    RtcStatus {
        device_id: String,
    },
    RtcSync {
        device_id: String,
        serial: String,
        automatic: bool,
    },
    RtcConfigure {
        device_id: String,
        serial: String,
        sources: u32,
        interval: u32,
    },
    RtcTimezone {
        device_id: String,
        serial: Option<String>,
        offset_minutes: Option<i32>,
    },
    RtcEnabled {
        device_id: String,
        serial: Option<String>,
        enabled: Option<bool>,
    },
    Settings,
    SetField {
        field: u32,
        value: u32,
    },
    SetPageOrder {
        order: Vec<u8>,
    },
    PageOrder { order: Option<Vec<u8>> },
    ResetSettings,
    RecorderStatus,
    Power,
    WifiProfiles,
    WifiStatus,
    WifiScan { index: Option<u8> },
    FlashPagePreference { value: Option<bool> },
    ForgetWifi,
    SaveWifiProfile {
        ssid: String,
        password: String,
    },
    RemoveWifiProfile {
        ssid: Vec<u8>,
    },
    ConnectSavedWifi,
    FlashControl {
        op: u8,
        config: Option<Vec<u8>>,
    },
    DisplayPreference {
        kind: u8,
        value: Option<u8>,
    },
    Configure {
        interval: u32,
        flush: u32,
    },
    ReadPage {
        batch: u32,
        row: u32,
        second_half: bool,
    },
    PlantReadPage { device_id: String, serial: String, batch: u32, row: u32 },
    StartPlantRecording { device_id: String, serial: String },
    Start,
    HaMonitorStatus,
    HaMonitorConfigure {
        #[serde(rename = "intervalS")]
        interval_s: u16,
    },
    HaMonitorSetArmed {
        armed: bool,
    },
    HaLiveStatus,
    HaLiveSet {
        enabled: bool,
    },
    MqttStatus,
    MqttConfigure {
        broker: String,
        port: u16,
        #[serde(rename = "intervalS")]
        interval_s: u16,
        username: String,
        password: String,
        #[serde(rename = "caPem", default)]
        ca_pem: String,
        compact: bool,
        #[serde(default = "default_true")]
        tls: bool,
    },
    MqttSetEnabled {
        enabled: bool,
    },
    MqttSetMode {
        compact: bool,
    },
    MqttReset,
    MqttDiagnostics,
    MqttSleepStatus,
    MqttSleepConfigure {
        enabled: bool,
        #[serde(rename = "intervalS")]
        interval_s: u16,
    },
    ConnectionStatus,
    ConnectionSet {
        link: u8,
        compact: bool,
    },
}

fn default_true() -> bool {
    true
}

#[tauri::command]
pub async fn manage_tinyspec(
    action: ManagementAction,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<Vec<u8>, String> {
    use device_core::ManagementRequest as Request;
    use ManagementAction::*;
    let mut state = state.lock().await;
    let limit = match &action {
        MqttConfigure { .. } | ConnectionSet { .. } => Duration::from_secs(5),
        _ => Duration::from_secs(2),
    };
    let request = match action {
        Capabilities => Request::Capabilities,
        RtcStatus { device_id } => {
            if state.connected_id.as_deref() != Some(&device_id) {
                return Err("RTC target changed".into());
            }
            Request::RtcStatus
        }
        RtcSync {
            device_id,
            serial,
            automatic,
        } => {
            if state.connected_id.as_deref() != Some(&device_id)
                || state.connected_serial.as_deref() != Some(&serial)
            {
                return Err("RTC target changed".into());
            }
            let source = match device_id.split_once(':').map(|(transport, _)| transport) {
                Some("usb") => 1,
                Some("ble") => 2,
                Some("wifi") => 4,
                _ => return Err("Unknown RTC transport".into()),
            };
            Request::RtcSync { source, automatic }
        }
        RtcConfigure {
            device_id,
            serial,
            sources,
            interval,
        } => {
            if state.connected_id.as_deref() != Some(&device_id)
                || state.connected_serial.as_deref() != Some(&serial)
            {
                return Err("RTC target changed".into());
            }
            Request::RtcConfigure { sources, interval }
        }
        RtcTimezone {
            device_id,
            serial,
            offset_minutes,
        } => {
            if state.connected_id.as_deref() != Some(&device_id) {
                return Err("RTC target changed".into());
            }
            if offset_minutes.is_some()
                && (serial.is_none() || state.connected_serial.as_deref() != serial.as_deref())
            {
                return Err("RTC target changed".into());
            }
            Request::RtcTimezone(offset_minutes)
        }
        RtcEnabled {
            device_id,
            serial,
            enabled,
        } => {
            if state.connected_id.as_deref() != Some(&device_id) {
                return Err("RTC target changed".into());
            }
            if enabled.is_some()
                && (serial.is_none() || state.connected_serial.as_deref() != serial.as_deref())
            {
                return Err("RTC target changed".into());
            }
            Request::RtcEnabled(enabled)
        }
        Settings => Request::ReadSettings,
        SetField { field, value } => Request::SetField(field, value),
        SetPageOrder { order } => Request::SetPageOrder(order),
        PageOrder { order } => Request::PageOrder(order),
        ResetSettings => Request::ResetSettings,
        Power => Request::ReadPower,
        WifiProfiles => Request::ReadWifiProfiles,
        WifiStatus => Request::ReadWifiStatus,
        WifiScan { index } => Request::WifiScan(index),
        FlashPagePreference { value } => Request::FlashPagePreference(value),
        ForgetWifi => Request::ForgetWifi,
        SaveWifiProfile { ssid, password } => Request::SaveWifiProfile {
            ssid: ssid.into_bytes(),
            password: password.into_bytes(),
        },
        RemoveWifiProfile { ssid } => Request::RemoveWifiProfile(ssid),
        ConnectSavedWifi => Request::ConnectSavedWifi,
        FlashControl { op, config } => Request::FlashControl { op, config },
        DisplayPreference { kind, value } => Request::DisplayPreference { kind, value },
        RecorderStatus => Request::RecorderStatus,
        Configure { interval, flush } => Request::ConfigureRecorder(interval, flush),
        ReadPage {
            batch,
            row,
            second_half,
        } => Request::ReadRecorder {
            batch,
            row,
            second_half,
        },
        PlantReadPage { device_id, serial, batch, row } => {
            if state.connected_id.as_deref() != Some(&device_id) || state.connected_serial.as_deref() != Some(&serial) {
                return Err("Connected device changed".into());
            }
            Request::ReadPlantRecorder { batch, row }
        }
        StartPlantRecording { device_id, serial } => {
            if state.connected_id.as_deref() != Some(&device_id) || state.connected_serial.as_deref() != Some(&serial) {
                return Err("Connected device changed".into());
            }
            Request::StartPlantRecorder
        }
        Start => {
            if let Err(error) = state.live.manage(Request::PrepareRecorder, limit).await {
                return Err(state.handle_session_error(&app, error).await);
            }
            Request::StartRecorder
        }
        HaMonitorStatus => Request::HaMonitorStatus,
        HaMonitorConfigure { interval_s } => Request::HaMonitorConfigure(interval_s),
        HaMonitorSetArmed { armed } => Request::HaMonitorSetArmed(armed),
        HaLiveStatus => Request::HaLiveStatus,
        HaLiveSet { enabled } => Request::HaLiveSet(enabled),
        MqttStatus => Request::MqttStatus,
        MqttConfigure {
            broker,
            port,
            interval_s,
            username,
            password,
            ca_pem,
            compact,
            tls,
        } => Request::MqttConfigure {
            broker,
            port,
            interval_s,
            username,
            password,
            ca_pem: ca_pem.into_bytes(),
            compact,
            tls,
        },
        MqttSetEnabled { enabled } => Request::MqttSetEnabled(enabled),
        MqttSetMode { compact } => Request::MqttSetMode { compact },
        MqttReset => Request::MqttReset,
        MqttDiagnostics => Request::MqttDiagnostics,
        MqttSleepStatus => Request::MqttSleepStatus,
        MqttSleepConfigure {
            enabled,
            interval_s,
        } => Request::MqttSleepConfigure {
            enabled,
            interval_s,
        },
        ConnectionStatus => Request::ConnectionStatus,
        ConnectionSet { link, compact } => Request::ConnectionSet { link, compact },
    };
    match state.live.manage(request, limit).await {
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(state.handle_session_error(&app, error).await),
    }
}

async fn fetch_coherent_spectrum_and_color(
    state: &mut DesktopMeasurement,
    app: &AppHandle,
    limit: Duration,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    use device_core::RuntimeQuery;

    let read_u32 = |buf: &[u8], byte_offset: usize| -> u32 {
        u32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
    };
    async fn fetch_color(
        state: &mut DesktopMeasurement,
        app: &AppHandle,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        let bytes = match state
            .live
            .query_runtime(RuntimeQuery::SensorCache, Some(5), limit)
            .await
        {
            Ok(bytes) => bytes,
            Err(error) => return Err(state.handle_session_error(app, error).await),
        };
        if bytes.len() != 96 {
            return Err(format!(
                "Invalid color cache response length ({})",
                bytes.len()
            ));
        }
        Ok(bytes)
    }
    async fn fetch_spec(
        state: &mut DesktopMeasurement,
        app: &AppHandle,
        limit: Duration,
    ) -> Result<Vec<u8>, String> {
        let bytes = match state
            .live
            .query_runtime(RuntimeQuery::Spectrum, None, limit)
            .await
        {
            Ok(bytes) => bytes,
            Err(error) => return Err(state.handle_session_error(app, error).await),
        };
        if bytes.len() != 964 {
            return Err(format!(
                "Invalid instrument spectrum response length ({})",
                bytes.len()
            ));
        }
        Ok(bytes)
    }

    // Fetch the small 96-byte color frame FIRST, then the 964-byte spectrum (which
    // snapshots on chunk 0 over BLE/USB/Wi-Fi). This keeps both snapshots within one
    // round-trip instead of spanning the multi-chunk spectrum transfer (~200-400 ms on BLE).
    let mut color = fetch_color(state, app, limit).await?;
    let mut spec = fetch_spec(state, app, limit).await?;
    for _ in 0..2 {
        let color_ts = read_u32(&color, 4);
        let spec_ts = read_u32(&spec, 96);
        if color_ts == spec_ts {
            return Ok((spec, color));
        }
        color = fetch_color(state, app, limit).await?;
        if read_u32(&color, 4) == spec_ts {
            return Ok((spec, color));
        }
        spec = fetch_spec(state, app, limit).await?;
    }
    let spec_ts = read_u32(&spec, 96);
    if read_u32(&color, 4) != spec_ts {
        if let Ok(post_color) = fetch_color(state, app, limit).await {
            if read_u32(&post_color, 4) == spec_ts {
                return Ok((spec, post_color));
            }
            if read_u32(&post_color, 4).abs_diff(spec_ts) < read_u32(&color, 4).abs_diff(spec_ts) {
                color = post_color;
            }
        }
    }
    Ok((spec, color))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlueLightReading {
    state: &'static str,
    band: Option<u8>,
    slider_position: Option<f64>,
    h_percent: Option<f64>,
    lux: Option<f64>,
    e_thr_lux: Option<f64>,
    k_bv_w_per_lm: Option<f64>,
    e_b_w_per_m2: Option<f64>,
    blue_share_percent: Option<f64>,
    timestamp_ms: u32,
    same_frame: bool,
    frame_delta_ms: u32,
    calibration_id: u32,
    model_id: u32,
    points: Vec<(u16, f64)>,
}

#[tauri::command]
pub async fn read_blue_light_screening(
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<BlueLightReading, String> {
    use measurement_service::{
        compute_blue_light_screening, BlueLightInput, BlueLightState, BLUE_DEFAULT_GAIN_PPM,
        BLUE_DEFAULT_MIN_MILLILUX,
    };

    let limit = Duration::from_secs(3);
    let (spec_bytes, color_bytes) = {
        let mut guard = state.lock().await;
        fetch_coherent_spectrum_and_color(&mut guard, &app, limit).await?
    };
    let read_u32 = |buf: &[u8], byte_offset: usize| -> u32 {
        u32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
    };
    let spec = &spec_bytes[96..];
    let spec_ts = read_u32(spec, 0);
    let spec_flags = read_u32(spec, 4);
    let spec_valid = read_u32(spec, 8) != 0;
    let spec_cal_id = read_u32(spec, 12);
    let spec_model_id = read_u32(spec, 16);
    let spec_status = read_u32(spec, 28);
    let mut values = [0u16; 401];
    for (idx, slot) in values.iter_mut().enumerate() {
        let offset = 64 + idx * 2;
        *slot = u16::from_le_bytes([spec[offset], spec[offset + 1]]);
    }

    let color_ts = read_u32(&color_bytes, 4);
    let color_flags = read_u32(&color_bytes, 16);
    let color_count = read_u32(&color_bytes, 20);
    let tcs_millilux = (color_count >= 13).then(|| read_u32(&color_bytes, 24 + 11 * 4));
    let color_cal_id = if color_count >= 13 {
        read_u32(&color_bytes, 24 + 12 * 4)
    } else {
        0
    };

    let frame_delta_ms = spec_ts.abs_diff(color_ts);
    let screening = compute_blue_light_screening(&BlueLightInput {
        spectrum_values: &values,
        spectrum_valid: spec_valid,
        spectrum_flags: spec_flags,
        spectrum_status: spec_status,
        spectrum_model_id: spec_model_id,
        spectrum_calibration_id: spec_cal_id,
        spectrum_timestamp_ms: spec_ts,
        color_timestamp_ms: color_ts,
        color_flags,
        color_calibration_id: color_cal_id,
        tcs_millilux,
        gain_ppm: BLUE_DEFAULT_GAIN_PPM,
        min_millilux: BLUE_DEFAULT_MIN_MILLILUX,
    });
    let state_label = match screening.state {
        BlueLightState::Ok => "ok",
        BlueLightState::Low => "low",
        BlueLightState::Saturated => "saturated",
        BlueLightState::Coverage => "coverage",
        BlueLightState::Invalid => "invalid",
        BlueLightState::Range => "range",
    };
    let points = if spec_valid {
        values
            .iter()
            .enumerate()
            .map(|(i, &v)| (380 + i as u16, f64::from(v) / 65_535.0))
            .collect()
    } else {
        Vec::new()
    };

    Ok(BlueLightReading {
        state: state_label,
        band: screening.band,
        slider_position: screening.slider_position,
        h_percent: screening.h_percent,
        lux: screening.lux,
        e_thr_lux: screening.e_thr_lux,
        k_bv_w_per_lm: screening.k_bv_w_per_lm,
        e_b_w_per_m2: screening.e_b_w_per_m2,
        blue_share_percent: screening.blue_share_percent,
        timestamp_ms: spec_ts,
        same_frame: frame_delta_ms == 0,
        frame_delta_ms,
        calibration_id: spec_cal_id,
        model_id: spec_model_id,
        points,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IrDetectionSnapshot {
    high_speed: bool,
    timestamp_ms: u32,
    integration_us: u32,
    gain_milli: u32,
    flags: u32,
    nir_counts: u32,
    vis_counts: u32,
    ready: bool,
    detected: bool,
    clipped: bool,
    device_ir_exclusive: bool,
    stale: bool,
    strength: u32,
    background: u32,
    peak: u32,
    history: Vec<u32>,
}

// Runtime 0x69 returns the same 64-sample cache used by the device display.
fn decode_ir_snapshot(raw: &[u8]) -> Result<IrDetectionSnapshot, String> {
    if raw.len() != 156 {
        return Err(format!(
            "Invalid high-speed IR frame length ({})",
            raw.len()
        ));
    }
    let word = |index: usize| u32::from_le_bytes(raw[index * 4..index * 4 + 4].try_into().unwrap());
    let count = word(6) as usize;
    if count > 64 {
        return Err("Invalid high-speed IR sample count".into());
    }
    let flags = word(1);
    Ok(IrDetectionSnapshot {
        high_speed: true,
        timestamp_ms: word(0),
        integration_us: 2002,
        gain_milli: word(2),
        flags,
        nir_counts: 0,
        vis_counts: 0,
        ready: flags & 1 != 0,
        detected: flags & 2 != 0,
        clipped: flags & 4 != 0,
        device_ir_exclusive: false,
        stale: false,
        strength: word(3),
        background: word(4),
        peak: word(5),
        history: raw[28..28 + count * 2]
            .chunks_exact(2)
            .map(|sample| u32::from(u16::from_le_bytes(sample.try_into().unwrap())))
            .collect(),
    })
}

#[cfg(test)]
mod ir_protocol_tests {
    use super::decode_ir_snapshot;

    #[test]
    fn decodes_device_waveform_and_rejects_invalid_frames() {
        let mut raw = [0u8; 156];
        for (i, value) in [1234u32, 3, 8000, 18, 55, 23, 3].into_iter().enumerate() {
            raw[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        raw[28..34].copy_from_slice(&[1, 0, 0, 1, 18, 0]);
        let snapshot = decode_ir_snapshot(&raw).unwrap();
        assert!(snapshot.high_speed && snapshot.ready && snapshot.detected);
        assert_eq!(snapshot.timestamp_ms, 1234);
        assert_eq!(snapshot.integration_us, 2002);
        assert_eq!(snapshot.gain_milli, 8000);
        assert_eq!(snapshot.history, [1, 256, 18]);
        assert!(decode_ir_snapshot(&raw[..155]).is_err());
        raw[24] = 65;
        assert!(decode_ir_snapshot(&raw).is_err());
    }
}

#[tauri::command]
pub async fn read_ir_detection(
    reset_mode: Option<String>,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<IrDetectionSnapshot, String> {
    use device_core::RuntimeQuery;
    const SENSOR_NEED_IR: u32 = 32;

    let mut guard = state.lock().await;
    if guard.ir_high_speed_supported != Some(false) {
        let reset = match reset_mode.as_deref() {
            Some("peak") => 1,
            Some("all") => 2,
            _ => 0,
        };
        match guard
            .live
            .query_runtime(
                RuntimeQuery::Infrared,
                Some(reset),
                Duration::from_millis(800),
            )
            .await
        {
            Ok(raw) => {
                guard.ir_high_speed_supported = Some(true);
                return decode_ir_snapshot(&raw);
            }
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::Unsupported)
                    || error.to_string().contains("rejected (5)") =>
            {
                guard.ir_high_speed_supported = Some(false);
            }
            Err(error) => return Err(guard.handle_session_error(&app, error).await),
        }
    }
    if guard
        .ir_legacy_window_at
        .map_or(true, |at| at.elapsed() >= Duration::from_millis(750))
    {
        guard.ir_legacy_window_at = Some(Instant::now());
        // Older firmware only supports the ordinary spectral cache.
        if let Err(error) = guard
            .request_sampling_window(1, 20, Duration::from_secs(1))
            .await
        {
            if device_core::is_remote_revoked_error(error.as_ref())
                || device_core::is_link_lost_error(error.as_ref())
            {
                return Err(guard.handle_session_error(&app, error).await);
            }
        }
    }
    match reset_mode.as_deref() {
        Some("all") => {
            guard.ir_detector.reset();
            guard.ir_last_timestamp = None;
            guard.ir_last_frame_at = None;
            guard.ir_last_reading = None;
        }
        Some("peak") => {
            guard.ir_detector.reset_peak();
            if let Some(reading) = guard.ir_last_reading.as_mut() {
                reading.peak = 0;
            }
        }
        _ => {}
    }

    // Check Runtime 0x62 sampling status (when supported) to detect whether the
    // instrument's own IR TEST page holds exclusive 2 ms ownership of the TCS3448.
    let (device_ms, device_ir_exclusive) = match guard
        .live
        .query_runtime(RuntimeQuery::SamplingStatus, None, Duration::from_secs(1))
        .await
    {
        Ok(bytes) if bytes.len() >= 36 => {
            let device_now = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
            let app_continuous = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
            (Some(device_now), (app_continuous & SENSOR_NEED_IR) != 0)
        }
        Err(error)
            if device_core::is_remote_revoked_error(error.as_ref())
                || device_core::is_link_lost_error(error.as_ref()) =>
        {
            return Err(guard.handle_session_error(&app, error).await);
        }
        _ => (None, false),
    };

    let raw = match guard
        .live
        .query_runtime(RuntimeQuery::SensorCache, Some(1), Duration::from_secs(2))
        .await
    {
        Ok(raw) => raw,
        Err(error)
            if device_core::is_remote_revoked_error(error.as_ref())
                || device_core::is_link_lost_error(error.as_ref()) =>
        {
            return Err(guard.handle_session_error(&app, error).await);
        }
        Err(_) if device_ir_exclusive => {
            let last = guard.ir_last_reading.clone();
            return Ok(IrDetectionSnapshot {
                high_speed: false,
                timestamp_ms: guard.ir_last_timestamp.unwrap_or(0),
                integration_us: 0,
                gain_milli: 0,
                flags: 0,
                nir_counts: 0,
                vis_counts: 0,
                ready: false,
                detected: false,
                clipped: false,
                device_ir_exclusive: true,
                stale: true,
                strength: 0,
                background: last.as_ref().map_or(0, |r| r.background),
                peak: last.as_ref().map_or(0, |r| r.peak),
                history: last.map_or_else(Vec::new, |r| r.history),
            });
        }
        Err(error) => return Err(guard.handle_session_error(&app, error).await),
    };
    if raw.len() != 96 {
        return Err(format!("Invalid raw spectral frame length ({})", raw.len()));
    }
    let word = |idx: usize| u32::from_le_bytes(raw[idx * 4..idx * 4 + 4].try_into().unwrap());
    let timestamp_ms = word(1);
    let integration_us = word(2);
    let gain_milli = word(3);
    let flags = word(4);
    let count = word(5);
    if count < 5 {
        return Err("Incomplete raw spectral channels for IR detection".into());
    }
    let nir_counts = word(6 + 3);
    let vis_counts = word(6 + 4);
    let clipped = (flags & tinyspec_driver::SPECTRUM_SATURATED) != 0;

    let reading = if device_ir_exclusive {
        guard
            .ir_last_reading
            .clone()
            .unwrap_or(measurement_service::IrReading {
                ready: false,
                detected: false,
                clipped: false,
                strength: 0,
                background: 0,
                peak: 0,
                history: Vec::new(),
            })
    } else if guard.ir_last_timestamp != Some(timestamp_ms) || guard.ir_last_reading.is_none() {
        guard.ir_last_timestamp = Some(timestamp_ms);
        guard.ir_last_frame_at = Some(Instant::now());
        let next = guard.ir_detector.update_with_exposure(
            nir_counts,
            vis_counts,
            integration_us,
            gain_milli,
            clipped,
        );
        guard.ir_last_reading = Some(next.clone());
        next
    } else {
        guard.ir_last_reading.clone().unwrap()
    };

    let frame_age_stale = device_ms.is_some_and(|now| now.wrapping_sub(timestamp_ms) > 2_500)
        || guard
            .ir_last_frame_at
            .is_some_and(|at| at.elapsed() > Duration::from_millis(2_500));
    let stale = device_ir_exclusive || frame_age_stale;

    Ok(IrDetectionSnapshot {
        high_speed: false,
        timestamp_ms,
        integration_us,
        gain_milli,
        flags,
        nir_counts,
        vis_counts,
        ready: reading.ready && !device_ir_exclusive,
        detected: reading.detected && !device_ir_exclusive,
        clipped: reading.clipped && !device_ir_exclusive,
        device_ir_exclusive,
        stale,
        strength: if device_ir_exclusive {
            0
        } else {
            reading.strength
        },
        background: reading.background,
        peak: reading.peak,
        history: reading.history,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlassSampleMeta {
    lux: f64,
    timestamp_ms: u32,
    model_id: u32,
    calibration_id: u32,
    nir_counts: u32,
    uv_counts: Option<u32>,
    uv_valid: bool,
}

impl GlassSampleMeta {
    fn from_sample(sample: &measurement_service::GlassSample) -> Self {
        Self {
            lux: f64::from(sample.millilux) / 1_000.0,
            timestamp_ms: sample.timestamp_ms,
            model_id: sample.model_id,
            calibration_id: sample.calibration_id,
            nir_counts: sample.raw_nir_counts,
            uv_counts: sample.raw_uv_counts,
            uv_valid: sample.uv_valid,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlassMetrics {
    vlt_percent: f64,
    irr855_percent: Option<f64>,
    uvr_percent: Option<f64>,
    blr_percent: Option<f64>,
    delta_uv: f64,
    scale_ratio: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlassMeasurementSnapshot {
    stage: &'static str,
    sample_state: &'static str,
    uv_available: bool,
    reference: Option<GlassSampleMeta>,
    live: Option<GlassSampleMeta>,
    metrics: Option<GlassMetrics>,
    reference_points: Vec<(u16, f64)>,
    live_points: Vec<(u16, f64)>,
}

#[tauri::command]
pub async fn read_glass_measurement(
    action: Option<String>,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<GlassMeasurementSnapshot, String> {
    use device_core::RuntimeQuery;
    use measurement_service::{
        build_glass_sample, compare_glass_samples, normalize_glass_preview, GlassComparisonError,
        GlassSampleError, GlassSampleInput, GlassUvInput,
    };

    let mode = action.as_deref();
    if mode == Some("reset") {
        let mut guard = state.lock().await;
        guard.glass_reference = None;
    }

    if mode == Some("capture") {
        let mut guard = state.lock().await;
        if let Some((latest, captured_at)) = guard.glass_latest.clone() {
            if captured_at.elapsed() <= Duration::from_secs(2) {
                let reference_points = normalize_glass_preview(&latest);
                let ref_meta = GlassSampleMeta::from_sample(&latest);
                let uv_available = latest.uv_valid;
                guard.glass_reference = Some(latest);
                return Ok(GlassMeasurementSnapshot {
                    stage: "live",
                    sample_state: "waiting",
                    uv_available,
                    reference: Some(ref_meta),
                    live: None,
                    metrics: None,
                    reference_points,
                    live_points: Vec::new(),
                });
            }
        }
    }

    let limit = Duration::from_secs(3);
    let (spec_bytes, color_bytes, uv_bytes, ref_timestamp_ms) = {
        let mut guard = state.lock().await;
        let ref_ts = guard.glass_reference.as_ref().map(|r| r.timestamp_ms);
        let (spec, color) = fetch_coherent_spectrum_and_color(&mut guard, &app, limit).await?;
        let uv = match guard
            .live
            .query_runtime(RuntimeQuery::SensorCache, Some(2), Duration::from_secs(1))
            .await
        {
            Ok(bytes) => Some(bytes),
            Err(error)
                if device_core::is_remote_revoked_error(error.as_ref())
                    || device_core::is_link_lost_error(error.as_ref()) =>
            {
                return Err(guard.handle_session_error(&app, error).await);
            }
            Err(_) => None,
        };
        (spec, color, uv, ref_ts)
    };

    if spec_bytes.len() != 964 {
        return Err(format!(
            "Invalid instrument spectrum response length ({})",
            spec_bytes.len()
        ));
    }
    if color_bytes.len() != 96 {
        return Err(format!(
            "Invalid color cache response length ({})",
            color_bytes.len()
        ));
    }

    let read_u32 = |buf: &[u8], byte_offset: usize| -> u32 {
        u32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
    };

    // First 96 bytes of 0x55 contain the same-exposure RuntimeSensorReading (raw spectral).
    let raw = &spec_bytes[..96];
    let raw_ts = read_u32(raw, 4);
    let raw_integration_us = read_u32(raw, 8);
    let raw_gain_milli = read_u32(raw, 12);
    let raw_flags = read_u32(raw, 16);
    let raw_count = read_u32(raw, 20);
    let raw_nir_counts = if raw_count >= 4 {
        read_u32(raw, 24 + 3 * 4)
    } else {
        0
    };

    // Remaining 868 bytes of 0x55 contain RuntimeSpectrum.
    let spec = &spec_bytes[96..];
    let spec_ts = read_u32(spec, 0);
    let spec_flags = read_u32(spec, 4);
    let spec_valid = read_u32(spec, 8) != 0;
    let spec_model_id = read_u32(spec, 16);
    let mut values = [0u16; 401];
    for (idx, slot) in values.iter_mut().enumerate() {
        let offset = 64 + idx * 2;
        *slot = u16::from_le_bytes([spec[offset], spec[offset + 1]]);
    }

    let color_ts = read_u32(&color_bytes, 4);
    let color_flags = read_u32(&color_bytes, 16);
    let color_count = read_u32(&color_bytes, 20);
    let color_x_micro = if color_count >= 2 {
        read_u32(&color_bytes, 24)
    } else {
        0
    };
    let color_y_micro = if color_count >= 2 {
        read_u32(&color_bytes, 24 + 4)
    } else {
        0
    };
    let tcs_millilux = (color_count >= 13).then(|| read_u32(&color_bytes, 24 + 11 * 4));
    let color_cal_id = if color_count >= 13 {
        read_u32(&color_bytes, 24 + 12 * 4)
    } else {
        0
    };

    let uv_input = uv_bytes.as_deref().and_then(|buf| {
        if buf.len() != 96 {
            return None;
        }
        let uv_ts = read_u32(buf, 4);
        let uv_int = read_u32(buf, 8);
        let uv_gain = read_u32(buf, 12);
        let uv_flags = read_u32(buf, 16);
        let uv_count = read_u32(buf, 20);
        if uv_count == 0 {
            return None;
        }
        if let Some(ref_ts) = ref_timestamp_ms {
            if (uv_ts.wrapping_sub(ref_ts) as i32) <= 0 {
                return None;
            }
        }
        let age_ms = spec_ts.abs_diff(uv_ts);
        if age_ms > 5_000 {
            return None;
        }
        Some(GlassUvInput {
            counts: read_u32(buf, 24),
            integration_us: uv_int,
            gain_milli: uv_gain,
            flags: uv_flags,
            timestamp_ms: uv_ts,
        })
    });

    let sample_result = build_glass_sample(&GlassSampleInput {
        spectrum_values: &values,
        spectrum_valid: spec_valid,
        spectrum_flags: spec_flags,
        spectrum_timestamp_ms: spec_ts,
        spectrum_model_id: spec_model_id,
        color_timestamp_ms: color_ts,
        color_flags,
        color_x_micro,
        color_y_micro,
        tcs_millilux,
        color_calibration_id: color_cal_id,
        raw_timestamp_ms: raw_ts,
        raw_flags,
        raw_integration_us,
        raw_gain_milli,
        raw_nir_counts,
        uv: uv_input,
    });

    let mut guard = state.lock().await;
    if let Ok(sample) = &sample_result {
        guard.glass_latest = Some((sample.clone(), Instant::now()));
        if mode == Some("capture") {
            let reference_points = normalize_glass_preview(sample);
            let ref_meta = GlassSampleMeta::from_sample(sample);
            let uv_available = sample.uv_valid;
            guard.glass_reference = Some(sample.clone());
            return Ok(GlassMeasurementSnapshot {
                stage: "live",
                sample_state: "waiting",
                uv_available,
                reference: Some(ref_meta),
                live: None,
                metrics: None,
                reference_points,
                live_points: Vec::new(),
            });
        }
    }

    let Some(reference) = guard.glass_reference.as_ref() else {
        return match sample_result {
            Ok(sample) => {
                let uv_available = sample.uv_valid;
                let live_points = normalize_glass_preview(&sample);
                let live_meta = GlassSampleMeta::from_sample(&sample);
                Ok(GlassMeasurementSnapshot {
                    stage: "reference",
                    sample_state: "ok",
                    uv_available,
                    reference: None,
                    live: Some(live_meta),
                    metrics: None,
                    reference_points: Vec::new(),
                    live_points,
                })
            }
            Err(err) => {
                let sample_state = match err {
                    GlassSampleError::Saturated => "saturated",
                    GlassSampleError::TimestampMismatch => "mismatch",
                    GlassSampleError::Invalid => "invalid",
                };
                Ok(GlassMeasurementSnapshot {
                    stage: "reference",
                    sample_state,
                    uv_available: uv_bytes.is_some(),
                    reference: None,
                    live: None,
                    metrics: None,
                    reference_points: Vec::new(),
                    live_points: Vec::new(),
                })
            }
        };
    };

    let ref_meta = GlassSampleMeta::from_sample(reference);
    let fallback_ref_points = normalize_glass_preview(reference);
    let uv_available = reference.uv_valid || uv_bytes.is_some();

    match sample_result {
        Ok(live) => {
            if (live.timestamp_ms.wrapping_sub(reference.timestamp_ms) as i32) <= 0 {
                return Ok(GlassMeasurementSnapshot {
                    stage: "live",
                    sample_state: "waiting",
                    uv_available,
                    reference: Some(ref_meta),
                    live: None,
                    metrics: None,
                    reference_points: fallback_ref_points,
                    live_points: Vec::new(),
                });
            }
            match compare_glass_samples(reference, &live) {
                Ok(cmp) => {
                    let live_meta = GlassSampleMeta::from_sample(&live);
                    Ok(GlassMeasurementSnapshot {
                        stage: "live",
                        sample_state: "ok",
                        uv_available: reference.uv_valid || live.uv_valid,
                        reference: Some(ref_meta),
                        live: Some(live_meta),
                        metrics: Some(GlassMetrics {
                            vlt_percent: cmp.vlt_percent,
                            irr855_percent: cmp.irr855_percent,
                            uvr_percent: cmp.uvr_percent,
                            blr_percent: cmp.blr_percent,
                            delta_uv: cmp.delta_uv,
                            scale_ratio: f64::from(cmp.scale_q16) / 65_536.0,
                        }),
                        reference_points: cmp.reference_points,
                        live_points: cmp.live_points,
                    })
                }
                Err(GlassComparisonError::ModelChanged) => Ok(GlassMeasurementSnapshot {
                    stage: "live",
                    sample_state: "modelChanged",
                    uv_available,
                    reference: Some(ref_meta),
                    live: None,
                    metrics: None,
                    reference_points: fallback_ref_points,
                    live_points: Vec::new(),
                }),
            }
        }
        Err(err) => {
            let sample_state = match err {
                GlassSampleError::Saturated => "saturated",
                GlassSampleError::TimestampMismatch => "mismatch",
                GlassSampleError::Invalid => "invalid",
            };
            Ok(GlassMeasurementSnapshot {
                stage: "live",
                sample_state,
                uv_available,
                reference: Some(ref_meta),
                live: None,
                metrics: None,
                reference_points: fallback_ref_points,
                live_points: Vec::new(),
            })
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructFrameRequest {
    channels: Vec<u16>,
    channel_layout: String,
    gain_milli: u32,
    integration_us: u32,
    calibration_factors: Option<Vec<u32>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructedFrameResponse {
    algorithm: &'static str,
    model_id: u32,
    calibration_applied: bool,
    points: Vec<(u16, f64)>,
    peak_nm: u16,
    direct_ra: Option<f64>,
    lux: Option<f64>,
    cct_k: Option<f64>,
    duv: Option<f64>,
    xy: Option<[f64; 2]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructedSummaryItem {
    peak_nm: Option<u16>,
    direct_ra: Option<f64>,
    lux: Option<f64>,
    cct_k: Option<f64>,
    duv: Option<f64>,
}

fn parse_calibration_factors(factors: Option<&[u32]>) -> Option<[u32; 13]> {
    let slice = factors?;
    if slice.len() != 13 {
        return None;
    }
    let mut out = [0u32; 13];
    out.copy_from_slice(slice);
    Some(out)
}

fn run_frame_reconstruction(
    channels: &[u16],
    channel_layout: &str,
    gain_milli: u32,
    integration_us: u32,
    calibration: Option<&[u32; 13]>,
) -> Result<measurement_service::ReconstructedSpectrum, String> {
    match channel_layout {
        "raw18" if channels.len() == 18 => {
            let mut arr = [0u16; 18];
            arr.copy_from_slice(channels);
            measurement_service::try_reconstruct_c09_spectrum(
                &arr,
                gain_milli,
                integration_us,
                calibration,
            )
            .map_err(|e| e.to_string())
        }
        "ordered12" if channels.len() == 12 => {
            let mut arr = [0u16; 12];
            arr.copy_from_slice(channels);
            measurement_service::try_reconstruct_c09_from_ordered_12(
                &arr,
                gain_milli,
                integration_us,
                calibration,
            )
            .map_err(|e| e.to_string())
        }
        _ => Err(format!(
            "Unsupported channel layout '{channel_layout}' with {} channels",
            channels.len()
        )),
    }
}

#[tauri::command]
pub fn reconstruct_spectrum_frame(
    request: ReconstructFrameRequest,
) -> Result<ReconstructedFrameResponse, String> {
    let cal = parse_calibration_factors(request.calibration_factors.as_deref());
    let rec = run_frame_reconstruction(
        &request.channels,
        &request.channel_layout,
        request.gain_milli,
        request.integration_us,
        cal.as_ref(),
    )?;
    Ok(ReconstructedFrameResponse {
        algorithm: rec.algorithm,
        model_id: rec.model_id,
        calibration_applied: rec.calibration_applied,
        points: rec.points,
        peak_nm: rec.peak_nm,
        direct_ra: rec.direct_ra,
        lux: rec.lux,
        cct_k: rec.cct_k,
        duv: rec.duv,
        xy: rec.xy,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructSummaryBatchRequest {
    channel_layout: String,
    calibration_factors: Option<Vec<u32>>,
    frames: Vec<ReconstructBatchFrame>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructBatchFrame {
    channels: Vec<u16>,
    gain_milli: u32,
    integration_us: u32,
}

#[tauri::command]
pub fn reconstruct_spectrum_summary_batch(
    request: ReconstructSummaryBatchRequest,
) -> Vec<ReconstructedSummaryItem> {
    let cal = parse_calibration_factors(request.calibration_factors.as_deref());
    request
        .frames
        .iter()
        .map(|frame| {
            match run_frame_reconstruction(
                &frame.channels,
                &request.channel_layout,
                frame.gain_milli,
                frame.integration_us,
                cal.as_ref(),
            ) {
                Ok(rec) => ReconstructedSummaryItem {
                    peak_nm: Some(rec.peak_nm),
                    direct_ra: rec.direct_ra,
                    lux: rec.lux,
                    cct_k: rec.cct_k,
                    duv: rec.duv,
                },
                Err(_) => ReconstructedSummaryItem {
                    peak_nm: None,
                    direct_ra: None,
                    lux: None,
                    cct_k: None,
                    duv: None,
                },
            }
        })
        .collect()
}

const RECORDER_PROGRESS_EVENT: &str = "recorder-download-progress";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderDownloadProgress {
    kind: &'static str,
    loaded: u32,
    total: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpectrumRecorderStatusPayload {
    interval_seconds: u32,
    flush_samples: u32,
    batches: u32,
    records: u32,
    capacity: u32,
    retention_seconds: u32,
    last_error: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedSpectrumRecord {
    boot_id: u32,
    first_slot_ms: u32,
    sample_index: u32,
    timestamp_ms: u32,
    elapsed_ms: u32,
    interval_seconds: u32,
    gain_milli: u32,
    integration_us: u32,
    channels: [u16; 18],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedSpectrumRecordsResponse {
    status: SpectrumRecorderStatusPayload,
    records: Vec<DownloadedSpectrumRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlantRecorderStatusPayload {
    records: u32,
    capacity: u32,
    retention_seconds: u32,
    batches: u32,
    last_error: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedPlantSample {
    session_id: u32,
    elapsed_ms: u64,
    timestamp_ms: u32,
    ppfd: f64,
    dose: f64,
    model_id: u32,
    calibration_id: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedPlantRecordsResponse {
    status: PlantRecorderStatusPayload,
    samples: Vec<DownloadedPlantSample>,
}

fn read_le_u32(bytes: &[u8], word_index: usize) -> u32 {
    let offset = word_index * 4;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn read_le_i32(bytes: &[u8], word_index: usize) -> i32 {
    let offset = word_index * 4;
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn decode_spectrum_status(bytes: &[u8]) -> Result<SpectrumRecorderStatusPayload, String> {
    if bytes.len() != 13 * 4 {
        return Err("Invalid spectrum recorder status length".into());
    }
    Ok(SpectrumRecorderStatusPayload {
        interval_seconds: read_le_u32(bytes, 0),
        flush_samples: read_le_u32(bytes, 1),
        batches: read_le_u32(bytes, 2),
        records: read_le_u32(bytes, 3),
        capacity: read_le_u32(bytes, 5),
        retention_seconds: read_le_u32(bytes, 7),
        last_error: read_le_i32(bytes, 8),
    })
}

#[tauri::command]
pub async fn download_spectrum_records(
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<DownloadedSpectrumRecordsResponse, String> {
    let mut guard = state.lock().await;
    let limit = Duration::from_secs(4);
    let expected_bytes = match guard
        .live
        .manage(device_core::ManagementRequest::RecorderStatus, limit)
        .await
    {
        Ok(bytes) => bytes,
        Err(error) => return Err(guard.handle_session_error(&app, error).await),
    };
    let expected = decode_spectrum_status(&expected_bytes)?;
    let _ = app.emit(
        RECORDER_PROGRESS_EVENT,
        RecorderDownloadProgress {
            kind: "spectrum",
            loaded: 0,
            total: expected.records,
        },
    );

    let mut raw_rows: Vec<(u32, u32, u32, u32, u32, u32, u32, [u16; 18])> =
        Vec::with_capacity(expected.records as usize);
    let mut batch = 0u32;
    let mut row = 0u32;
    let mut use_legacy_split = false;
    let mut second_half = false;

    loop {
        if !use_legacy_split {
            match guard
                .live
                .manage(
                    device_core::ManagementRequest::ReadRecorderFull { batch, row },
                    limit,
                )
                .await
            {
                Ok(data) => {
                    if data.len() != 364 {
                        return Err("Invalid spectrum recorder page length".into());
                    }
                    let count = read_le_u32(&data, 12) as usize;
                    let next_batch = read_le_u32(&data, 9);
                    let next_row = read_le_u32(&data, 10);
                    let done = read_le_u32(&data, 11) != 0;
                    let boot_id = read_le_u32(&data, 14);
                    let first_slot_ms = read_le_u32(&data, 15);
                    let interval_seconds = read_le_u32(&data, 16);
                    let gain_milli = read_le_u32(&data, 17);
                    let integration_us = read_le_u32(&data, 18);
                    if count > 8 {
                        return Err("Invalid spectrum recorder row count".into());
                    }
                    for frame in 0..count {
                        let base = 76 + frame * 36;
                        let mut channels = [0u16; 18];
                        for ch in 0..18 {
                            channels[ch] = u16::from_le_bytes([
                                data[base + ch * 2],
                                data[base + ch * 2 + 1],
                            ]);
                        }
                        let ts = first_slot_ms
                            .wrapping_add((frame as u32).wrapping_mul(interval_seconds).wrapping_mul(1000));
                        raw_rows.push((
                            boot_id,
                            first_slot_ms,
                            frame as u32,
                            ts,
                            interval_seconds,
                            gain_milli,
                            integration_us,
                            channels,
                        ));
                    }
                    if raw_rows.len() > expected.records as usize {
                        return Err("Spectrum records changed during download".into());
                    }
                    let _ = app.emit(
                        RECORDER_PROGRESS_EVENT,
                        RecorderDownloadProgress {
                            kind: "spectrum",
                            loaded: raw_rows.len() as u32,
                            total: expected.records,
                        },
                    );
                    if done {
                        break;
                    }
                    if count == 0 || (batch == next_batch && row == next_row) {
                        return Err("Spectrum recorder cursor did not advance".into());
                    }
                    batch = next_batch;
                    row = next_row;
                    continue;
                }
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::Unsupported) =>
                {
                    use_legacy_split = true;
                }
                Err(error) => return Err(guard.handle_session_error(&app, error).await),
            }
        }

        let data = match guard
            .live
            .manage(
                device_core::ManagementRequest::ReadRecorder {
                    batch,
                    row,
                    second_half,
                },
                limit,
            )
            .await
        {
            Ok(bytes) => bytes,
            Err(error) => return Err(guard.handle_session_error(&app, error).await),
        };
        if data.len() < 72 {
            return Err("Invalid spectrum recorder page length".into());
        }
        let count = read_le_u32(&data, 12) as usize;
        if count > 4 || data.len() != 72 + count * 36 {
            return Err("Invalid spectrum recorder page length".into());
        }
        let next_batch = read_le_u32(&data, 9);
        let next_row = read_le_u32(&data, 10);
        let done = read_le_u32(&data, 11) != 0;
        let boot_id = read_le_u32(&data, 13);
        let first_slot_ms = read_le_u32(&data, 14);
        let interval_seconds = read_le_u32(&data, 15);
        let gain_milli = read_le_u32(&data, 16);
        let integration_us = read_le_u32(&data, 17);
        for frame in 0..count {
            let sample_index = frame as u32 + if second_half { 4 } else { 0 };
            let base = 72 + frame * 36;
            let mut channels = [0u16; 18];
            for ch in 0..18 {
                channels[ch] = u16::from_le_bytes([data[base + ch * 2], data[base + ch * 2 + 1]]);
            }
            let ts = first_slot_ms
                .wrapping_add(sample_index.wrapping_mul(interval_seconds).wrapping_mul(1000));
            raw_rows.push((
                boot_id,
                first_slot_ms,
                sample_index,
                ts,
                interval_seconds,
                gain_milli,
                integration_us,
                channels,
            ));
        }
        if raw_rows.len() > expected.records as usize {
            return Err("Spectrum records changed during download".into());
        }
        let _ = app.emit(
            RECORDER_PROGRESS_EVENT,
            RecorderDownloadProgress {
                kind: "spectrum",
                loaded: raw_rows.len() as u32,
                total: expected.records,
            },
        );
        if done {
            break;
        }
        let same_cursor = batch == next_batch && row == next_row;
        if same_cursor && (second_half || count != 4) {
            return Err("Spectrum recorder cursor did not advance".into());
        }
        second_half = same_cursor;
        batch = next_batch;
        row = next_row;
    }

    let final_bytes = match guard
        .live
        .manage(device_core::ManagementRequest::RecorderStatus, limit)
        .await
    {
        Ok(bytes) => bytes,
        Err(error) => return Err(guard.handle_session_error(&app, error).await),
    };
    let final_status = decode_spectrum_status(&final_bytes)?;
    if raw_rows.len() != expected.records as usize
        || final_status.records != expected.records
        || final_status.batches != expected.batches
    {
        return Err("Spectrum records changed during download".into());
    }

    let mut base_by_boot = std::collections::HashMap::<u32, u32>::new();
    let records = raw_rows
        .into_iter()
        .map(
            |(
                boot_id,
                first_slot_ms,
                sample_index,
                timestamp_ms,
                interval_seconds,
                gain_milli,
                integration_us,
                channels,
            )| {
                let base_ts = *base_by_boot.entry(boot_id).or_insert(timestamp_ms);
                let elapsed_ms = timestamp_ms.wrapping_sub(base_ts);
                DownloadedSpectrumRecord {
                    boot_id,
                    first_slot_ms,
                    sample_index,
                    timestamp_ms,
                    elapsed_ms,
                    interval_seconds,
                    gain_milli,
                    integration_us,
                    channels,
                }
            },
        )
        .collect();

    Ok(DownloadedSpectrumRecordsResponse {
        status: final_status,
        records,
    })
}

#[tauri::command]
pub async fn download_plant_records(
    device_id: String,
    serial: String,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<DownloadedPlantRecordsResponse, String> {
    let mut guard = state.lock().await;
    if guard.connected_id.as_deref() != Some(device_id.as_str())
        || guard.connected_serial.as_deref() != Some(serial.as_str())
    {
        return Err("Active instrument changed before reading PPFD records".into());
    }
    let limit = Duration::from_secs(4);
    let mut batch = 0u32;
    let mut row = 0u32;
    let mut expected: Option<u32> = None;
    let mut status_out: Option<PlantRecorderStatusPayload> = None;
    let mut samples = Vec::<DownloadedPlantSample>::new();

    loop {
        let data = match guard
            .live
            .manage(
                device_core::ManagementRequest::ReadPlantRecorder { batch, row },
                limit,
            )
            .await
        {
            Ok(bytes) => bytes,
            Err(error) => return Err(guard.handle_session_error(&app, error).await),
        };
        if data.len() != 364 {
            return Err("Invalid PPFD recorder page length".into());
        }
        let count = read_le_u32(&data, 12) as usize;
        let total = read_le_u32(&data, 3);
        let next_batch = read_le_u32(&data, 9);
        let next_row = read_le_u32(&data, 10);
        let done = read_le_u32(&data, 11) != 0;
        let session_id = read_le_u32(&data, 14);
        let first_slot_ms = read_le_u32(&data, 15);
        let interval_s = read_le_u32(&data, 16);
        let gain_milli = read_le_u32(&data, 17);
        if read_le_u32(&data, 0) != 60
            || read_le_u32(&data, 1) != 1
            || count > 8
            || (count > 0 && (interval_s != 60 || gain_milli != 0))
        {
            return Err("Invalid PPFD recorder page header".into());
        }
        if expected.is_none() {
            expected = Some(total);
            status_out = Some(PlantRecorderStatusPayload {
                records: total,
                capacity: read_le_u32(&data, 5),
                retention_seconds: read_le_u32(&data, 8),
                batches: read_le_u32(&data, 2),
                last_error: read_le_i32(&data, 13),
            });
            samples.reserve(total as usize);
        }
        let expected_total = expected.unwrap();
        if total != expected_total {
            return Err("PPFD records changed during download".into());
        }
        for i in 0..count {
            let offset = 76 + i * 36;
            let field = |idx: usize| {
                u32::from_le_bytes(data[offset + idx * 4..offset + idx * 4 + 4].try_into().unwrap())
            };
            let elapsed_ms = u64::from(field(0)) * 1000;
            let timestamp_ms = first_slot_ms.wrapping_add((i as u32).wrapping_mul(interval_s).wrapping_mul(1000));
            let ppfd = f64::from(field(1)) / 1000.0;
            let dose_u64 = u64::from(field(2)) | (u64::from(field(3)) << 32);
            let dose = (dose_u64 as f64) / 1e6;
            samples.push(DownloadedPlantSample {
                session_id,
                elapsed_ms,
                timestamp_ms,
                ppfd,
                dose,
                model_id: field(4),
                calibration_id: field(5),
            });
        }
        if samples.len() > expected_total as usize {
            return Err("PPFD records changed during download".into());
        }
        let _ = app.emit(
            RECORDER_PROGRESS_EVENT,
            RecorderDownloadProgress {
                kind: "plant",
                loaded: samples.len() as u32,
                total: expected_total,
            },
        );
        if done {
            if samples.len() != expected_total as usize {
                return Err("Incomplete PPFD recorder download".into());
            }
            break;
        }
        if count == 0 || (batch == next_batch && row == next_row) {
            return Err("PPFD recorder cursor did not advance".into());
        }
        batch = next_batch;
        row = next_row;
    }

    Ok(DownloadedPlantRecordsResponse {
        status: status_out.unwrap_or(PlantRecorderStatusPayload {
            records: 0,
            capacity: 0,
            retention_seconds: 0,
            batches: 0,
            last_error: 0,
        }),
        samples,
    })
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
mod hardware_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a TinySpec attached by USB and advertising BLE"]
    async fn auto_scan_usb_and_ble_together() {
        let (usb, wifi, ble) = tokio::join!(scan_usb(), scan_wifi(), discover());
        let usb = usb.unwrap();
        let (_, ble) = ble.unwrap();
        println!(
            "USB: {:?}",
            usb.iter()
                .map(|candidate| (&candidate.id, &candidate.serial))
                .collect::<Vec<_>>()
        );
        println!(
            "BLE: {:?}",
            ble.iter()
                .map(|candidate| &candidate.id)
                .collect::<Vec<_>>()
        );
        println!(
            "Wi-Fi: {:?}",
            wifi.unwrap()
                .iter()
                .map(|candidate| &candidate.id)
                .collect::<Vec<_>>()
        );
        assert!(!usb.is_empty());
        assert!(!ble.is_empty());
    }
}
