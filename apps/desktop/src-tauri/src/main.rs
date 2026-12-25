#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_update;
mod measurement;
mod queries;
mod releases;
mod sdk_package;

use device_core::DriverRegistry;
use measurement::{
    connect_tinyspec, disconnect_tinyspec, download_plant_records, download_spectrum_records,
    manage_tinyspec, read_blue_light_screening, read_flicker_waveform, read_glass_measurement,
    read_ir_detection, read_live_metric, read_live_spectrum, reconstruct_spectrum_frame,
    reconstruct_spectrum_summary_batch, scan_tinyspec, MeasurementState,
};
use tauri::Manager;

fn main() {
    let mut drivers = DriverRegistry::default();
    drivers
        .register(Box::new(tinyspec_driver::TinySpecDriver))
        .expect("duplicate TinySpec driver registration");

    tauri::Builder::default()
        .manage(drivers)
        .manage(releases::UpgradeLock::default())
        .manage(releases::LocalSdkStore::default())
        .manage(app_update::AppUpdateLock::default())
        .manage(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .expect("initialize TinySpec Wi-Fi client"),
        )
        .manage(MeasurementState::default())
        .invoke_handler(tauri::generate_handler![
            scan_tinyspec,
            app_update::check_app_update,
            app_update::download_and_install_app_update,
            releases::check_cos_release,
            releases::check_sdk_releases,
            releases::open_sdk_releases,
            releases::open_sdk_archive_download,
            releases::import_local_sdk_package,
            releases::import_local_sdk_paths,
            releases::get_local_sdk_package,
            releases::clear_local_sdk_package,
            releases::list_usb_update_targets,
            releases::list_ble_iap_targets,
            releases::install_sdk_runtime_usb,
            releases::install_sdk_runtime_ble_iap,
            releases::install_sdk_app_usb,
            releases::install_sdk_app_wifi,
            releases::install_sdk_app_ble,
            queries::query_device,
            queries::set_device_page,
            queries::request_sampling_window,
            manage_tinyspec,
            connect_tinyspec,
            read_live_spectrum,
            read_live_metric,
            read_flicker_waveform,
            read_blue_light_screening,
            read_glass_measurement,
            read_ir_detection,
            reconstruct_spectrum_frame,
            reconstruct_spectrum_summary_batch,
            download_spectrum_records,
            download_plant_records,
            disconnect_tinyspec
        ])
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let handle = app.handle().clone();
                let closing_window = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let handle = handle.clone();
                        let closing_window = closing_window.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = disconnect_tinyspec(handle.state::<MeasurementState>()).await;
                            let _ = closing_window.destroy();
                        });
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run XANJEE TinySpec Studio");
}
