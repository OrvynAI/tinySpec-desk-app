fn main() {
    let commands = &[
        "scan_tinyspec",
        "check_sdk_releases",
        "list_usb_update_targets",
        "install_sdk_runtime_usb",
        "install_sdk_app_usb",
        "install_sdk_app_wifi",
        "install_sdk_app_ble",
        "query_device",
        "set_device_page",
        "request_sampling_window",
        "manage_tinyspec",
        "connect_tinyspec",
        "read_live_spectrum",
        "read_live_metric",
        "read_flicker_waveform",
        "disconnect_tinyspec",
    ];
    let manifest = tauri_build::AppManifest::new().commands(commands);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to build Tauri app permissions");
}
