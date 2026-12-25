//! Platform-independent interfaces for statically registered device drivers.

use std::{error::Error, future::Future, pin::Pin, time::Duration};

pub type DeviceError = Box<dyn Error + Send + Sync>;
pub type DeviceTask<'a, T> = Pin<Box<dyn Future<Output = Result<T, DeviceError>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub model: String,
    pub serial_number: Option<String>,
    pub firmware_version: Option<String>,
    pub protocol_version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Spectrum,
    Color,
    Illuminance,
    Ultraviolet,
    AmbientLight,
    Flicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpectrumUnit {
    RawCounts,
    RelativeIntensity,
    WattsPerSquareMeterPerNanometer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    pub wavelength_nm: Vec<f64>,
    pub values: Vec<f64>,
    pub unit: SpectrumUnit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpectrumFrame {
    pub timestamp_ms: u32,
    pub integration_us: u32,
    pub gain_milli: u32,
    pub flags: u32,
    pub spectrum: Spectrum,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MetricValue {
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

#[derive(Debug, Clone, PartialEq)]
pub enum MetricReading {
    Sample {
        timestamp_ms: u32,
        flags: u32,
        value: MetricValue,
    },
    SensorError(i8),
    Unsupported,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlickerWaveform {
    pub timestamp_ms: u32,
    pub counts: Vec<u16>,
}

#[derive(Clone)]
pub enum ManagementRequest {
    Capabilities,
    RtcStatus,
    RtcSync {
        source: u32,
        automatic: bool,
    },
    RtcConfigure {
        sources: u32,
        interval: u32,
    },
    RtcTimezone(Option<i32>),
    RtcEnabled(Option<bool>),
    ReadSettings,
    SetField(u32, u32),
    SetPageOrder(Vec<u8>),
    PageOrder(Option<Vec<u8>>),
    ResetSettings,
    RecorderStatus,
    ReadPower,
    ReadWifiProfiles,
    ReadWifiStatus,
    WifiScan(Option<u8>),
    FlashPagePreference(Option<bool>),
    ForgetWifi,
    SaveWifiProfile {
        ssid: Vec<u8>,
        password: Vec<u8>,
    },
    RemoveWifiProfile(Vec<u8>),
    ConnectSavedWifi,
    FlashControl {
        op: u8,
        config: Option<Vec<u8>>,
    },
    DisplayPreference {
        kind: u8,
        value: Option<u8>,
    },
    ConfigureRecorder(u32, u32),
    ReadRecorder {
        batch: u32,
        row: u32,
        second_half: bool,
    },
    ReadRecorderFull {
        batch: u32,
        row: u32,
    },
    ReadPlantRecorder { batch: u32, row: u32 },
    StartPlantRecorder,
    PrepareRecorder,
    StartRecorder,
    HaMonitorStatus,
    HaMonitorConfigure(u16),
    HaMonitorSetArmed(bool),
    HaLiveStatus,
    HaLiveSet(bool),
    MqttStatus,
    MqttConfigure {
        broker: String,
        port: u16,
        interval_s: u16,
        username: String,
        password: String,
        ca_pem: Vec<u8>,
        compact: bool,
        tls: bool,
    },
    MqttSetEnabled(bool),
    MqttSetMode {
        compact: bool,
    },
    MqttReset,
    MqttDiagnostics,
    MqttSleepStatus,
    MqttSleepConfigure {
        enabled: bool,
        interval_s: u16,
    },
    ConnectionStatus,
    ConnectionSet {
        link: u8,
        compact: bool,
    },
}

#[derive(Debug, Clone, Copy)]
#[repr(u8)]
pub enum RuntimeQuery {
    RuntimeInfo = 1,
    Identity = 2,
    BootInfo = 3,
    Description = 4,
    AppInfo = 0x40,
    RemotePage = 0x68,
    Board = 0x50,
    Metrics = 0x51,
    Backlight = 0x53,
    Spectrum = 0x55,
    LightQuality = 0x56,
    ModelDiagnostics = 0x57,
    Plant = 0x58,
    DisplaySettings = 0x5b,
    SensorCache = 0x5e,
    Key = 0x5f,
    UsbStatus = 0x60,
    Calibration = 0x61,
    SamplingStatus = 0x62,
    Power = 0x65,
    CommandCapabilities = 0x66,
    Settings = 0x67,
    Infrared = 0x69,
}

pub const RUNTIME_QUERY_MAX: usize = 964;

/// One open transport endpoint. Implementations define the byte-stream or
/// message semantics required by their driver.
pub trait Transport: Send {
    fn write<'a>(&'a mut self, bytes: &'a [u8], timeout: Duration) -> DeviceTask<'a, ()>;
    fn read(&mut self, timeout: Duration) -> DeviceTask<'_, Vec<u8>>;
    fn close(&mut self) -> DeviceTask<'_, ()>;
}

/// Native Runtime query links (USB OIAP and Wi-Fi HTTP).
#[derive(Debug)]
pub struct RuntimeReply {
    pub status: u8,
    pub data: Vec<u8>,
}

pub trait RuntimeTransport: Send {
    fn query<'a>(
        &'a mut self,
        command: u8,
        argument: &'a [u8],
        timeout: Duration,
    ) -> DeviceTask<'a, RuntimeReply>;

    /// Native sensor records use the same 24 little-endian words as GATT.
    fn sensor(&mut self, kind: u8, timeout: Duration) -> DeviceTask<'_, RuntimeReply> {
        Box::pin(async move { self.query(0x5e, &[kind], timeout).await })
    }

    /// Optional Wi-Fi HTTP portal endpoint (`GET /api/wifi/saved`, API 1.52).
    /// Returns `Ok(None)` when unsupported by the transport or firmware.
    fn list_saved_wifi_http(&mut self, _timeout: Duration) -> DeviceTask<'_, Option<Vec<Vec<u8>>>> {
        Box::pin(async { Ok(None) })
    }

    /// Optional Wi-Fi HTTP portal endpoint (`POST /api/wifi/delete`, API 1.52).
    /// Returns `Ok(None)` when unsupported by the transport or firmware.
    fn delete_saved_wifi_http<'a>(
        &'a mut self,
        _ssid: &'a [u8],
        _timeout: Duration,
    ) -> DeviceTask<'a, Option<Vec<Vec<u8>>>> {
        Box::pin(async { Ok(None) })
    }

    /// Flash page visibility is currently exposed only by the device HTTP portal.
    fn flash_page_preference(
        &mut self,
        _value: Option<bool>,
        _timeout: Duration,
    ) -> DeviceTask<'_, Option<bool>> {
        Box::pin(async { Ok(None) })
    }

    fn capabilities(&self) -> &[Capability];
    fn close(&mut self) -> DeviceTask<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// An open, identified device. Dropping a session must release its endpoint
/// and cancel outstanding work even when explicit disconnect is skipped.
pub trait DeviceSession: Send {
    fn identity(&self) -> &DeviceIdentity;
    fn capabilities(&self) -> &[Capability];
    /// Returns None while a connected device has no complete frame.
    fn acquire_spectrum(&mut self, timeout: Duration) -> DeviceTask<'_, Option<SpectrumFrame>>;
    fn read_metric(
        &mut self,
        _metric: Capability,
        _timeout: Duration,
    ) -> DeviceTask<'_, MetricReading> {
        Box::pin(async { Ok(MetricReading::Unsupported) })
    }
    fn read_flicker_waveform(
        &mut self,
        _timeout: Duration,
    ) -> DeviceTask<'_, Option<FlickerWaveform>> {
        Box::pin(async { Ok(None) })
    }
    fn manage(
        &mut self,
        _request: ManagementRequest,
        _timeout: Duration,
    ) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "Device management unavailable",
            )
            .into())
        })
    }
    fn query_runtime(
        &mut self,
        _query: RuntimeQuery,
        _argument: Option<u8>,
        _timeout: Duration,
    ) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "Runtime queries unavailable",
            )
            .into())
        })
    }
    fn request_sampling_window(
        &mut self,
        _mask: u8,
        _duration_100ms: u8,
        _timeout: Duration,
    ) -> DeviceTask<'_, ()> {
        Box::pin(async {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "Background sampling window unavailable",
            )
            .into())
        })
    }
    fn disconnect(self: Box<Self>) -> DeviceTask<'static, ()>;
}

pub trait DeviceDriver: Send + Sync {
    fn id(&self) -> &'static str;

    /// Returns None when the endpoint does not identify as a supported device.
    fn probe<'a>(
        &'a self,
        transport: &'a mut dyn Transport,
        timeout: Duration,
    ) -> DeviceTask<'a, Option<DeviceIdentity>>;

    /// Revalidates endpoint identity and negotiates capabilities.
    fn connect(
        &self,
        transport: Box<dyn Transport>,
        timeout: Duration,
    ) -> DeviceTask<'_, Box<dyn DeviceSession>>;
}

#[derive(Default)]
pub struct DriverRegistry {
    drivers: Vec<Box<dyn DeviceDriver>>,
}

impl DriverRegistry {
    pub fn register(&mut self, driver: Box<dyn DeviceDriver>) -> Result<(), &'static str> {
        let id = driver.id();
        if self.get(id).is_some() {
            return Err(id);
        }
        self.drivers.push(driver);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&dyn DeviceDriver> {
        self.drivers
            .iter()
            .map(Box::as_ref)
            .find(|driver| driver.id() == id)
    }

    pub fn ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.drivers.iter().map(|driver| driver.id())
    }
}

/// Returns true when the instrument explicitly revoked the remote control session
/// (Runtime status 8).
pub fn is_remote_revoked_error(error: &(dyn Error + 'static)) -> bool {
    let mut current: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(err) = current {
        if err.to_string().contains("rejected (8)") {
            return true;
        }
        current = err.source();
    }
    false
}

/// Returns true when `error` indicates that the underlying transport link was
/// disconnected, unplugged, closed, or timed out, as opposed to an application-
/// or protocol-level rejection from a still-connected instrument.
pub fn is_link_lost_error(error: &(dyn Error + 'static)) -> bool {
    let mut current: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(err) = current {
        if let Some(io_err) = err.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind;
            if matches!(
                io_err.kind(),
                ErrorKind::BrokenPipe
                    | ErrorKind::NotConnected
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::ConnectionRefused
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::TimedOut
            ) {
                return true;
            }
            if let Some(code) = io_err.raw_os_error() {
                if is_os_link_lost_code(code) {
                    return true;
                }
            }
        }
        let message = err.to_string();
        if message == "deadline has elapsed" {
            return true;
        }
        current = err.source();
    }
    false
}

#[cfg(unix)]
fn is_os_link_lost_code(code: i32) -> bool {
    // EIO (5), ENXIO (6, "Device not configured" on macOS USB unplug),
    // EBADF (9), ENODEV (19), EPIPE (32), plus macOS/Linux socket disconnect codes.
    matches!(
        code,
        5 | 6 | 9 | 19 | 32 | 50 | 51 | 54 | 57 | 58 | 64 | 65 | 100..=113
    )
}

#[cfg(windows)]
fn is_os_link_lost_code(code: i32) -> bool {
    // ERROR_FILE_NOT_FOUND (2), ERROR_ACCESS_DENIED (5), ERROR_INVALID_HANDLE (6),
    // ERROR_BAD_COMMAND (22), ERROR_GEN_FAILURE (31), ERROR_SEM_TIMEOUT (121),
    // ERROR_OPERATION_ABORTED (995), ERROR_DEVICE_NOT_CONNECTED (1167).
    matches!(code, 2 | 5 | 6 | 22 | 31 | 121 | 995 | 1167)
}

#[cfg(not(any(unix, windows)))]
fn is_os_link_lost_code(_code: i32) -> bool {
    false
}

#[cfg(test)]
mod error_classification_tests {
    use super::*;
    use std::io;

    #[test]
    fn classifies_transport_disconnects_and_ignores_protocol_rejections() {
        let broken_pipe: DeviceError = io::Error::from(io::ErrorKind::BrokenPipe).into();
        assert!(is_link_lost_error(broken_pipe.as_ref()));
        assert!(!is_remote_revoked_error(broken_pipe.as_ref()));

        let timed_out: DeviceError =
            io::Error::new(io::ErrorKind::TimedOut, "USB query timed out").into();
        assert!(is_link_lost_error(timed_out.as_ref()));

        let not_connected: DeviceError =
            io::Error::new(io::ErrorKind::NotConnected, "No active device").into();
        assert!(is_link_lost_error(not_connected.as_ref()));

        let unsupported: DeviceError =
            io::Error::new(io::ErrorKind::Unsupported, "Runtime queries unavailable").into();
        assert!(!is_link_lost_error(unsupported.as_ref()));

        let rejected_5: DeviceError = io::Error::other("Runtime query rejected (5)").into();
        assert!(!is_link_lost_error(rejected_5.as_ref()));
        assert!(!is_remote_revoked_error(rejected_5.as_ref()));

        let rejected_8: DeviceError = io::Error::other("Runtime query rejected (8)").into();
        assert!(!is_link_lost_error(rejected_8.as_ref()));
        assert!(is_remote_revoked_error(rejected_8.as_ref()));
    }
}
