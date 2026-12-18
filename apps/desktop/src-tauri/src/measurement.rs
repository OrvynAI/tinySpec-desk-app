use device_core::{DriverRegistry, RuntimeTransport};
use measurement_service::LiveMeasurement;
use serde::Serialize;
use std::{net::SocketAddrV4, time::Duration};
use tauri::State;
use tinyspec_transports::{usb, wifi};
use tokio::sync::Mutex;

#[cfg(any(target_os = "macos", target_os = "windows"))]
use {
    tinyspec_driver::{DRIVER_ID, SERVICE_UUID, VALUE_UUID},
    tinyspec_transports::ble::BleScan,
};

pub type MeasurementState = Mutex<DesktopMeasurement>;

#[derive(Default)]
pub struct DesktopMeasurement {
    live: LiveMeasurement,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    ble_scan: Option<BleScan>,
    discovered: Vec<DeviceCandidate>,
    connected_id: Option<String>,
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
        self.live.disconnect().await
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
            (name_match || service_match).then(|| DeviceCandidate {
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
                let mut link = wifi::WifiLink::with_endpoint(client, endpoint.address);
                let identity = tinyspec_driver::probe_runtime(&mut link, Duration::from_secs(2))
                    .await
                    .ok()?;
                if endpoint.serial.is_some() && endpoint.serial != identity.serial_number {
                    return None;
                }
                Some(DeviceCandidate {
                    id: format!("wifi:{}", endpoint.address),
                    name: identity.model,
                    transport: "Wi-Fi",
                    serial: identity.serial_number,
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
    state.live.start(session);
    state.connected_id = Some(id);
    Ok(info)
}

#[tauri::command]
pub async fn read_live_spectrum(
    state: State<'_, MeasurementState>,
) -> Result<Option<LiveSpectrum>, String> {
    state
        .lock()
        .await
        .live
        .poll(Duration::from_secs(2))
        .await
        .map(|frame| {
            frame.map(|frame| {
                let relative_spectrum = measurement_service::estimate_relative_spectrum(
                    &frame,
                    &tinyspec_driver::VISIBLE_BANDS,
                    tinyspec_driver::SPECTRUM_SATURATED,
                )
                .map(|points| RelativeSpectrum {
                    algorithm: "tinyspec-nominal-bandwidth-pchip-v1",
                    points,
                });
                LiveSpectrum {
                    timestamp_ms: frame.timestamp_ms,
                    integration_us: frame.integration_us,
                    gain_milli: frame.gain_milli,
                    flags: frame.flags,
                    wavelength_nm: frame.spectrum.wavelength_nm,
                    counts: frame.spectrum.values,
                    relative_spectrum,
                }
            })
        })
        .map_err(|error| error.to_string())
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
    let reading = state
        .lock()
        .await
        .live
        .poll_metric(capability, Duration::from_secs(2))
        .await
        .map_err(|error| error.to_string())?;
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
                        equivalent_counts: estimated.map(|(equivalent, _)| equivalent),
                        daylight_uvi: estimated
                            .and_then(|(_, tenths)| tenths.map(|value| f64::from(value) / 10.0)),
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
    state: State<'_, MeasurementState>,
) -> Result<Option<LiveWaveform>, String> {
    state
        .lock()
        .await
        .live
        .flicker_waveform(Duration::from_secs(3))
        .await
        .map(|item| {
            item.map(|frame| LiveWaveform {
                timestamp_ms: frame.timestamp_ms,
                counts: frame.counts,
            })
        })
        .map_err(|error| error.to_string())
}

#[derive(serde::Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ManagementAction {
    Capabilities,
    Settings,
    SetField {
        field: u32,
        value: u32,
    },
    SetPageOrder {
        order: Vec<u8>,
    },
    ResetSettings,
    RecorderStatus,
    Power,
    WifiProfiles,
    SaveWifiProfile {
        ssid: String,
        password: String,
    },
    RemoveWifiProfile {
        ssid: Vec<u8>,
    },
    ConnectSavedWifi,
    Configure {
        interval: u32,
        flush: u32,
    },
    ReadPage {
        batch: u32,
        row: u32,
        second_half: bool,
    },
    Start,
}

#[tauri::command]
pub async fn manage_tinyspec(
    action: ManagementAction,
    state: State<'_, MeasurementState>,
) -> Result<Vec<u8>, String> {
    use device_core::ManagementRequest as Request;
    use ManagementAction::*;
    let mut state = state.lock().await;
    let limit = Duration::from_secs(2);
    let request = match action {
        Capabilities => Request::Capabilities,
        Settings => Request::ReadSettings,
        SetField { field, value } => Request::SetField(field, value),
        SetPageOrder { order } => Request::SetPageOrder(order),
        ResetSettings => Request::ResetSettings,
        Power => Request::ReadPower,
        WifiProfiles => Request::ReadWifiProfiles,
        SaveWifiProfile { ssid, password } => Request::SaveWifiProfile {
            ssid: ssid.into_bytes(),
            password: password.into_bytes(),
        },
        RemoveWifiProfile { ssid } => Request::RemoveWifiProfile(ssid),
        ConnectSavedWifi => Request::ConnectSavedWifi,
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
        Start => {
            state
                .live
                .manage(Request::PrepareRecorder, limit)
                .await
                .map_err(|e| e.to_string())?;
            Request::StartRecorder
        }
    };
    state
        .live
        .manage(request, limit)
        .await
        .map_err(|e| e.to_string())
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
