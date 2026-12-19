//! Explicit RTC hardware tests. These synchronize the selected instrument to the host clock.
use device_core::{DeviceSession, ManagementRequest};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tinyspec_transports::{usb, wifi};

const LIMIT: Duration = Duration::from_secs(3);

fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn time(data: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

fn verify_target(session: &dyn DeviceSession) {
    let expected = std::env::var("TINYSPEC_TEST_SERIAL").expect("Select instrument serial");
    assert_eq!(
        session.identity().serial_number.as_deref(),
        Some(expected.as_str())
    );
}

async fn sync(session: &mut dyn DeviceSession, source: u32) -> Vec<u8> {
    verify_target(session);
    let status = session
        .manage(ManagementRequest::RtcStatus, LIMIT)
        .await
        .unwrap();
    assert_eq!(status.len(), 56, "RTC firmware capability unavailable");
    let synced = session
        .manage(
            ManagementRequest::RtcSync {
                source,
                automatic: false,
            },
            LIMIT,
        )
        .await
        .unwrap();
    assert_eq!(word(&synced, 4), 1);
    assert_eq!(word(&synced, 52), source);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert!((time(&synced, 16) - now).abs() <= 3000);
    assert_ne!(word(&synced, 44), u32::MAX);
    println!(
        "RTC source {source}, estimated error {} ms",
        word(&synced, 44)
    );
    synced
}

#[tokio::test]
#[ignore = "synchronizes and temporarily configures the selected USB instrument"]
async fn usb_rtc() {
    let port = std::env::var("TINYSPEC_TEST_PORT").expect("Select USB port");
    let link = usb::UsbLink::open(&port).unwrap();
    let mut session = tinyspec_driver::connect_runtime(Box::new(link), LIMIT)
        .await
        .unwrap();
    let first = sync(&mut *session, 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let second = sync(&mut *session, 1).await;
    assert!(time(&second, 24) > time(&first, 24));
    assert_ne!(time(&second, 32), i64::MIN);
    println!("RTC second synchronization offset {} ms", time(&second, 32));

    let sources = word(&second, 8);
    let interval = word(&second, 12);
    let test_sources = sources & !1;
    let test_interval = if interval == 60 { 120 } else { 60 };
    let configured = session
        .manage(
            ManagementRequest::RtcConfigure {
                sources: test_sources,
                interval: test_interval,
            },
            LIMIT,
        )
        .await;
    let auto = if configured.is_ok() {
        session
            .manage(
                ManagementRequest::RtcSync {
                    source: 1,
                    automatic: true,
                },
                LIMIT,
            )
            .await
    } else {
        Err("RTC configuration failed".into())
    };
    let restored = session
        .manage(ManagementRequest::RtcConfigure { sources, interval }, LIMIT)
        .await
        .unwrap();
    assert_eq!(
        (word(&restored, 8), word(&restored, 12)),
        (sources, interval)
    );
    let configured = configured.unwrap();
    assert_eq!(
        (word(&configured, 8), word(&configured, 12)),
        (test_sources, test_interval)
    );
    assert_eq!(
        time(&auto.unwrap(), 24),
        time(&second, 24),
        "Disabled source unexpectedly synchronized"
    );
    session.disconnect().await.unwrap();
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tokio::test]
#[ignore = "synchronizes a selected instrument advertising TinySpec BLE"]
async fn ble_rtc() {
    use tinyspec_driver::{connect_ble_runtime, SERVICE_UUID, VALUE_UUID};
    use tinyspec_transports::ble::BleScan;
    let (scan, devices) = BleScan::discover(Duration::from_secs(5)).await.unwrap();
    let selected = std::env::var("TINYSPEC_TEST_BLE_ID").ok();
    let candidates: Vec<_> = devices
        .iter()
        .filter(|adv| {
            if let Some(id) = &selected {
                return &adv.id == id;
            }
            adv.services
                .iter()
                .any(|uuid| uuid.as_u128() == SERVICE_UUID)
                || adv
                    .name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("tinyspec"))
        })
        .collect();
    assert_eq!(
        candidates.len(),
        1,
        "Select one instrument using TINYSPEC_TEST_BLE_ID"
    );
    let link = scan
        .open(&candidates[0].id, SERVICE_UUID, VALUE_UUID)
        .await
        .unwrap();
    let mut session = connect_ble_runtime(Box::new(link), LIMIT).await.unwrap();
    sync(&mut *session, 2).await;
    session.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "synchronizes a selected instrument reachable over Wi-Fi"]
async fn wifi_rtc() {
    let ip = std::env::var("TINYSPEC_TEST_IP")
        .expect("Select device Wi-Fi address")
        .parse()
        .unwrap();
    let link = wifi::WifiLink::new(wifi::WifiLink::client().unwrap(), ip);
    let mut session = tinyspec_driver::connect_runtime(Box::new(link), LIMIT)
        .await
        .unwrap();
    sync(&mut *session, 4).await;
    session.disconnect().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a USB RTC reference at least ten minutes old; synchronizes and restores configuration"]
async fn usb_rtc_auto_learning() {
    let port = std::env::var("TINYSPEC_TEST_PORT").expect("Select USB port");
    let link = usb::UsbLink::open(&port).unwrap();
    let mut session = tinyspec_driver::connect_runtime(Box::new(link), LIMIT)
        .await
        .unwrap();
    verify_target(&*session);
    let before = session
        .manage(ManagementRequest::RtcStatus, LIMIT)
        .await
        .unwrap();
    assert_eq!(before.len(), 56);
    assert_eq!(word(&before, 4), 1);
    assert_eq!(word(&before, 52), 1, "Seed using the USB source first");
    let host_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert!(
        host_now - time(&before, 24) >= 600_000,
        "Allow at least ten minutes to observe drift"
    );
    let sources = word(&before, 8);
    let interval = word(&before, 12);
    let configured = session
        .manage(
            ManagementRequest::RtcConfigure {
                sources: sources | 1,
                interval: 60,
            },
            LIMIT,
        )
        .await;
    let learned = if configured.is_ok() {
        session
            .manage(
                ManagementRequest::RtcSync {
                    source: 1,
                    automatic: true,
                },
                LIMIT,
            )
            .await
    } else {
        Err("RTC configuration failed".into())
    };
    let restored = session
        .manage(ManagementRequest::RtcConfigure { sources, interval }, LIMIT)
        .await
        .unwrap();
    assert_eq!(
        (word(&restored, 8), word(&restored, 12)),
        (sources, interval)
    );
    configured.unwrap();
    let learned = learned.unwrap();
    assert!(
        time(&learned, 24) > time(&before, 24),
        "Automatic sync did not run"
    );
    assert_eq!(word(&learned, 52), 1);
    assert!(
        word(&learned, 48) > word(&before, 48),
        "No physical drift sample learned"
    );
    assert!(
        word(&before, 44) > word(&learned, 44),
        "Estimated error did not reduce after synchronization"
    );
    println!(
        "RTC physical offset {} ms; drift {} ppm; training windows {}; estimated error {} → {} ms",
        time(&learned, 32),
        i32::from_le_bytes(learned[40..44].try_into().unwrap()),
        word(&learned, 48),
        word(&before, 44),
        word(&learned, 44)
    );
    session.disconnect().await.unwrap();
}
