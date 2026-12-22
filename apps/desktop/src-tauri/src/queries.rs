use crate::measurement::MeasurementState;
use device_core::{RuntimeQuery, RuntimeTransport};
use reqwest::Client;
use serde::Deserialize;
use std::{net::Ipv4Addr, time::Duration};
use tauri::{AppHandle, State};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Query {
    Runtime,
    Identity,
    Boot,
    Description,
    App,
    Board,
    Metrics,
    Backlight,
    Spectrum,
    Quality,
    Model,
    Plant,
    Settings,
    Raw,
    Uv,
    Ambient,
    Key,
    Usb,
    Calibration,
    SamplingStatus,
}

impl Query {
    fn operation(self) -> (RuntimeQuery, Option<u8>) {
        use RuntimeQuery::*;
        match self {
            Self::Runtime => (RuntimeInfo, None),
            Self::Identity => (Identity, None),
            Self::Boot => (BootInfo, None),
            Self::Description => (Description, None),
            Self::App => (AppInfo, None),
            Self::Board => (Board, None),
            Self::Metrics => (Metrics, None),
            Self::Backlight => (Backlight, None),
            Self::Spectrum => (Spectrum, None),
            Self::Quality => (LightQuality, None),
            Self::Model => (ModelDiagnostics, None),
            Self::Plant => (Plant, None),
            Self::Settings => (Settings, None),
            Self::Raw => (SensorCache, Some(1)),
            Self::Uv => (SensorCache, Some(2)),
            Self::Ambient => (SensorCache, Some(3)),
            Self::Key => (Key, None),
            Self::Usb => (UsbStatus, None),
            Self::Calibration => (Calibration, None),
            Self::SamplingStatus => (SamplingStatus, None),
        }
    }
}

#[tauri::command]
pub async fn query_device(
    query: Query,
    wifi_ip: Option<Ipv4Addr>,
    wifi: State<'_, Client>,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<Vec<u8>, String> {
    let (operation, argument) = query.operation();
    let Some(ip) = wifi_ip else {
        let mut guard = state.lock().await;
        return match guard
            .query_runtime(operation, argument, Duration::from_secs(4))
            .await
        {
            Ok(bytes) => Ok(bytes),
            Err(error) => Err(guard.handle_session_error(&app, error).await),
        };
    };
    wifi_query(&wifi, ip, operation, argument).await
}

#[tauri::command]
pub async fn set_device_page(
    page: u8,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<Vec<u8>, String> {
    if page >= 13 && page != 0xfd && page != 0xfe {
        return Err("Invalid instrument page".into());
    }
    let mut state = state.lock().await;
    let limit = Duration::from_secs(3);
    match state
        .query_runtime(RuntimeQuery::RemotePage, Some(page), limit)
        .await
    {
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(state.handle_session_error(&app, error).await),
    }
}

#[tauri::command]
pub async fn request_sampling_window(
    mask: u8,
    duration_100ms: u8,
    app: AppHandle,
    state: State<'_, MeasurementState>,
) -> Result<(), String> {
    if mask == 0 || (mask & !0x1f) != 0 || duration_100ms > 50 {
        return Err("Invalid background sampling window request".into());
    }
    let mut state = state.lock().await;
    let limit = Duration::from_secs(2);
    match state
        .request_sampling_window(mask, duration_100ms, limit)
        .await
    {
        Ok(()) => Ok(()),
        Err(error) => Err(state.handle_session_error(&app, error).await),
    }
}

pub async fn wifi_query(
    wifi: &Client,
    ip: Ipv4Addr,
    operation: RuntimeQuery,
    argument: Option<u8>,
) -> Result<Vec<u8>, String> {
    if !(ip.is_private() || ip.is_link_local()) {
        return Err("Enter the instrument's private IPv4 address".into());
    }
    let mut link = tinyspec_transports::wifi::WifiLink::new(wifi.clone(), ip);
    let argument: Vec<_> = argument.into_iter().collect();
    let reply = link
        .query(operation as u8, &argument, Duration::from_secs(5))
        .await
        .map_err(|error| error.to_string())?;
    if reply.status != 0 {
        return Err(format!("Runtime query rejected ({})", reply.status));
    }
    if reply.data.is_empty() {
        return Err("Empty Runtime query response".into());
    }
    Ok(reply.data)
}
