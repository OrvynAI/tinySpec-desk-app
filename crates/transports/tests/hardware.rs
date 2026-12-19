//! Opt-in read-only validation against an attached TinySpec instrument.
use device_core::{Capability, MetricReading, RuntimeQuery};
use std::time::Duration;
use tinyspec_transports::{usb, wifi};

#[tokio::test]
#[ignore = "requires a TinySpec connected over USB"]
async fn usb_discover_and_measure() {
    let ports = usb::candidates().unwrap();
    assert!(!ports.is_empty(), "No native USB instruments");
    for port in ports {
        let Ok(link) = usb::UsbLink::open(&port) else {
            continue;
        };
        let Ok(mut session) =
            tinyspec_driver::connect_runtime(Box::new(link), Duration::from_secs(3)).await
        else {
            continue;
        };
        println!("USB {port}: {:?}", session.identity());
        let mut timestamps = Vec::new();
        for _ in 0..20 {
            if let Some(frame) = session
                .acquire_spectrum(Duration::from_secs(2))
                .await
                .unwrap()
            {
                if !timestamps.contains(&frame.timestamp_ms) {
                    println!(
                        "Spectrum timestamp {}: {} channels",
                        frame.timestamp_ms,
                        frame.spectrum.values.len()
                    );
                    timestamps.push(frame.timestamp_ms);
                }
                if timestamps.len() >= 2 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(timestamps.len() >= 2, "No fresh USB spectrum");
        for metric in [
            Capability::Ultraviolet,
            Capability::AmbientLight,
            Capability::Color,
            Capability::Illuminance,
            Capability::Flicker,
        ] {
            if !session.capabilities().contains(&metric) {
                continue;
            }
            for _ in 0..10 {
                let reading = session
                    .read_metric(metric, Duration::from_secs(2))
                    .await
                    .unwrap();
                if let MetricReading::Sample { .. } = reading {
                    println!("{metric:?}: {reading:?}");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        let status = session
            .query_runtime(RuntimeQuery::SamplingStatus, None, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(status.len(), 36);
        session.disconnect().await.unwrap();
        return;
    }
    panic!("No compatible TinySpec Runtime responded");
}

#[tokio::test]
#[ignore = "requires an instrument reachable through the local Wi-Fi network"]
async fn wifi_measure() {
    let client = wifi::WifiLink::client().unwrap();
    let link = if let Ok(endpoint) = std::env::var("TINYSPEC_TEST_ENDPOINT") {
        wifi::WifiLink::with_endpoint(client, endpoint.parse().unwrap())
    } else {
        let ip = std::env::var("TINYSPEC_TEST_IP")
            .expect("TINYSPEC_TEST_IP")
            .parse()
            .unwrap();
        wifi::WifiLink::new(client, ip)
    };
    let mut session = tinyspec_driver::connect_runtime(Box::new(link), Duration::from_secs(3))
        .await
        .unwrap();
    println!("Wi-Fi: {:?}", session.identity());
    for _ in 0..20 {
        if let Some(frame) = session
            .acquire_spectrum(Duration::from_secs(2))
            .await
            .unwrap()
        {
            println!(
                "Spectrum timestamp {}: {} channels",
                frame.timestamp_ms,
                frame.spectrum.values.len()
            );
            let power = session
                .manage(
                    device_core::ManagementRequest::ReadPower,
                    Duration::from_secs(2),
                )
                .await
                .unwrap();
            assert_eq!(power.len(), 16);
            let settings = session
                .manage(
                    device_core::ManagementRequest::ReadSettings,
                    Duration::from_secs(2),
                )
                .await
                .unwrap();
            assert_eq!(settings.len(), 100);
            for metric in [
                Capability::Color,
                Capability::Illuminance,
                Capability::Ultraviolet,
                Capability::AmbientLight,
                Capability::Flicker,
            ] {
                for _ in 0..12 {
                    if let MetricReading::Sample { .. } = session
                        .read_metric(metric, Duration::from_secs(3))
                        .await
                        .unwrap()
                    {
                        println!("Wi-Fi {metric:?} sample");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
            session.disconnect().await.unwrap();
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("No Wi-Fi spectrum");
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tokio::test]
#[ignore = "requires a TinySpec on its Bluetooth connection page"]
async fn ble_discover_and_measure() {
    use tinyspec_driver::{connect_ble_runtime, SERVICE_UUID, VALUE_UUID};
    use tinyspec_transports::ble::BleScan;
    let (scan, advertisements) = BleScan::discover(Duration::from_secs(5)).await.unwrap();
    let device = advertisements
        .iter()
        .find(|adv| {
            adv.name
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("tinyspec"))
                || adv
                    .services
                    .iter()
                    .any(|uuid| uuid.as_u128() == SERVICE_UUID)
        })
        .expect("No TinySpec BLE advertisement");
    println!("BLE {}", device.id);
    let link = scan
        .open(&device.id, SERVICE_UUID, VALUE_UUID)
        .await
        .unwrap();
    let mut session = connect_ble_runtime(Box::new(link), Duration::from_secs(3))
        .await
        .unwrap();
    println!("BLE identity: {:?}", session.identity());
    assert!(session.identity().serial_number.is_some());
    let mut timestamps = Vec::new();
    for _ in 0..20 {
        if let Some(frame) = session
            .acquire_spectrum(Duration::from_secs(2))
            .await
            .unwrap()
        {
            if !timestamps.contains(&frame.timestamp_ms) {
                println!(
                    "Spectrum timestamp {}: {} channels",
                    frame.timestamp_ms,
                    frame.spectrum.values.len()
                );
                timestamps.push(frame.timestamp_ms);
            }
            if timestamps.len() >= 2 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(timestamps.len() >= 2);
    for metric in [
        Capability::Color,
        Capability::Illuminance,
        Capability::Ultraviolet,
        Capability::AmbientLight,
        Capability::Flicker,
    ] {
        let mut sampled = false;
        for _ in 0..12 {
            if let MetricReading::Sample { .. } = session
                .read_metric(metric, Duration::from_secs(3))
                .await
                .unwrap()
            {
                println!("BLE {metric:?} sample");
                sampled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert!(sampled, "No BLE {metric:?} sample");
    }
    assert_eq!(
        session
            .manage(
                device_core::ManagementRequest::ReadPower,
                Duration::from_secs(2)
            )
            .await
            .unwrap()
            .len(),
        16
    );
    assert_eq!(
        session
            .manage(
                device_core::ManagementRequest::ReadSettings,
                Duration::from_secs(2)
            )
            .await
            .unwrap()
            .len(),
        100
    );
    // Select the already active Bluetooth page; this exercises the common empty ACK.
    assert!(session
        .query_runtime(RuntimeQuery::RemotePage, Some(6), Duration::from_secs(3))
        .await
        .unwrap()
        .is_empty());
    session.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "explicitly switches the attached instrument page for hardware testing"]
async fn usb_select_page() {
    use device_core::RuntimeTransport;
    let page: u8 = std::env::var("TINYSPEC_TEST_PAGE")
        .expect("TINYSPEC_TEST_PAGE")
        .parse()
        .unwrap();
    let ports = usb::candidates().unwrap();
    let port = std::env::var("TINYSPEC_TEST_PORT").unwrap_or_else(|_| {
        assert_eq!(
            ports.len(),
            1,
            "Select one instrument for this test: {ports:?}"
        );
        ports[0].clone()
    });
    assert!(ports.contains(&port));
    let mut link = usb::UsbLink::open(&port).unwrap();
    println!(
        "USB {:?}",
        tinyspec_driver::probe_runtime(&mut link, Duration::from_secs(2))
            .await
            .unwrap()
    );
    let capabilities = link.query(0x66, &[], Duration::from_secs(2)).await.unwrap();
    assert_eq!(capabilities.status, 0);
    assert_eq!(capabilities.data.len(), 32);
    assert_ne!(capabilities.data[0x68 / 8] & (1 << (0x68 % 8)), 0);
    let result = link
        .query(0x68, &[page], Duration::from_secs(3))
        .await
        .unwrap();
    assert_eq!(result.status, 0);
    assert!(result.data.is_empty());
    println!("Page {page} accepted");
}

#[tokio::test]
#[ignore = "requires an instrument connected to the same LAN and advertising DNS-SD"]
async fn wifi_discover_lan() {
    let endpoints = wifi::candidates(Duration::from_secs(6)).await.unwrap();
    println!("DNS-SD endpoints: {endpoints:?}");
    for endpoint in endpoints {
        let client = wifi::WifiLink::client().unwrap();
        let mut link = wifi::WifiLink::with_endpoint(client, endpoint.address);
        if let Ok(identity) =
            tinyspec_driver::probe_runtime(&mut link, Duration::from_secs(3)).await
        {
            assert_eq!(endpoint.serial, identity.serial_number);
            println!(
                "Verified discovered instrument: {} {:?}",
                endpoint.address, identity
            );
            return;
        }
    }
    panic!("No TinySpec on the local network advertised by DNS-SD");
}

#[tokio::test]
#[ignore = "requires a Runtime 1.50 instrument on the local network"]
async fn wifi_profiles_read() {
    let ip = std::env::var("TINYSPEC_TEST_IP")
        .expect("TINYSPEC_TEST_IP")
        .parse()
        .unwrap();
    let link = wifi::WifiLink::new(wifi::WifiLink::client().unwrap(), ip);
    let mut session = tinyspec_driver::connect_runtime(Box::new(link), Duration::from_secs(3))
        .await
        .unwrap();
    let data = session
        .manage(
            device_core::ManagementRequest::ReadWifiProfiles,
            Duration::from_secs(3),
        )
        .await
        .unwrap();
    assert!((1..=3).contains(&data[0]));
    let mut offset = 1;
    for _ in 0..data[0] {
        let length = usize::from(data[offset]);
        assert!((1..=32).contains(&length));
        offset += length + 1;
    }
    assert_eq!(offset, data.len());
    println!(
        "Read {} Wi-Fi profiles through the shared Runtime session",
        data[0]
    );
    session.disconnect().await.unwrap();
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tokio::test]
#[ignore = "requires a TinySpec on its Bluetooth page and switches its measurement pages"]
async fn ble_page_sampling_flicker() {
    use tinyspec_driver::{connect_ble_runtime, SERVICE_UUID, VALUE_UUID};
    use tinyspec_transports::ble::BleScan;
    let (scan, advertisements) = BleScan::discover(Duration::from_secs(5)).await.unwrap();
    let device = advertisements
        .iter()
        .find(|adv| {
            adv.name
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("tinyspec"))
                || adv
                    .services
                    .iter()
                    .any(|uuid| uuid.as_u128() == SERVICE_UUID)
        })
        .expect("No TinySpec BLE advertisement");
    let link = scan
        .open(&device.id, SERVICE_UUID, VALUE_UUID)
        .await
        .unwrap();
    let limit = Duration::from_secs(3);
    let mut session = connect_ble_runtime(Box::new(link), limit).await.unwrap();
    session
        .query_runtime(RuntimeQuery::RemotePage, Some(0), limit)
        .await
        .unwrap();
    session
        .request_sampling_window(15, 20, limit)
        .await
        .unwrap();
    let mut spectrum_stamps = Vec::new();
    for _ in 0..15 {
        if let Some(frame) = session.acquire_spectrum(limit).await.unwrap() {
            if !spectrum_stamps.contains(&frame.timestamp_ms) {
                spectrum_stamps.push(frame.timestamp_ms);
            }
        }
        if spectrum_stamps.len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(240)).await;
    }
    assert!(spectrum_stamps.len() >= 2, "Spectrum page never updated");
    println!("Spectrum page timestamps: {spectrum_stamps:?}");
    session
        .query_runtime(RuntimeQuery::RemotePage, Some(5), limit)
        .await
        .unwrap();
    let start = std::time::Instant::now();
    let mut next_renewal = start;
    let mut stable_spectrum = None;
    let mut flicker_stamps = Vec::new();
    let mut full_waveforms = 0;
    while start.elapsed() < Duration::from_secs(12) {
        if std::time::Instant::now() >= next_renewal {
            session.request_sampling_window(8, 20, limit).await.unwrap();
            next_renewal = std::time::Instant::now() + Duration::from_millis(750);
        }
        if let MetricReading::Sample {
            timestamp_ms,
            value,
            ..
        } = session
            .read_metric(Capability::Flicker, limit)
            .await
            .unwrap()
        {
            if !flicker_stamps.contains(&timestamp_ms) {
                println!("Flicker {timestamp_ms}: {value:?}");
                flicker_stamps.push(timestamp_ms);
            }
        }
        let status = session
            .query_runtime(RuntimeQuery::SamplingStatus, None, limit)
            .await
            .unwrap();
        assert_eq!(status.len(), 36);
        let word = |i: usize| u32::from_le_bytes(status[4 * i..4 * i + 4].try_into().unwrap());
        println!(
            "sampling time={} local={} remote={} spectrum={} flicker={}",
            word(0),
            word(1),
            word(2),
            word(5),
            word(8)
        );
        if start.elapsed() >= Duration::from_secs(4) {
            assert_eq!(word(1) & 1, 0, "Device continues requesting spectrum");
            assert_eq!(word(2) & 1, 0, "Desktop spectrum lease remains active");
            if let Some(stamp) = stable_spectrum {
                assert_eq!(word(5), stamp, "Spectrum updated on flicker page");
            }
            stable_spectrum = Some(word(5));
            if full_waveforms == 0 {
                if let Some(wave) = session.read_flicker_waveform(limit).await.unwrap() {
                    if wave.counts.len() == 512 {
                        println!(
                            "Waveform timestamp={}, samples={}",
                            wave.timestamp_ms,
                            wave.counts.len()
                        );
                        full_waveforms += 1;
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(240)).await;
    }
    assert!(stable_spectrum.is_some());
    assert!(
        flicker_stamps.len() >= 3,
        "Flicker cache did not refresh repeatedly"
    );
    assert!(
        full_waveforms >= 1,
        "No complete flicker waveform under the available light"
    );
    session
        .query_runtime(RuntimeQuery::RemotePage, Some(0), limit)
        .await
        .unwrap();
    let mut restored = false;
    for _ in 0..15 {
        if let Some(frame) = session.acquire_spectrum(limit).await.unwrap() {
            if Some(frame.timestamp_ms) != stable_spectrum {
                restored = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(240)).await;
    }
    assert!(restored, "Spectrum did not resume after returning");
    session
        .query_runtime(RuntimeQuery::RemotePage, Some(6), limit)
        .await
        .unwrap();
    session.disconnect().await.unwrap();
}
