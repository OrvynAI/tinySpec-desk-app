use btleplug::{
    api::{
        Central, CentralState, CharPropFlags, Characteristic, Manager as _, Peripheral as _,
        ScanFilter, ValueNotification, WriteType,
    },
    platform::{Adapter, Manager, Peripheral},
};
use device_core::{DeviceError, DeviceTask, RuntimeReply, Transport};
use futures_util::{Stream, StreamExt};
use std::{
    io,
    pin::Pin,
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::Mutex,
    time::{sleep, timeout},
};
use uuid::Uuid;

const APP_STREAM_UUID: u128 = 0xc0ffee00_0054_494e_5953_504554530005;
const IAP_RESULT_UUID: u128 = 0xc0ffee54_494e_5953_5045_434941500003;
type Notifications = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(4);

pub struct Advertisement {
    pub id: String,
    pub name: Option<String>,
    pub services: Vec<Uuid>,
}

#[derive(Clone)]
pub struct BleScan {
    adapter: Adapter,
}

impl BleScan {
    pub async fn discover(duration: Duration) -> Result<(Self, Vec<Advertisement>), DeviceError> {
        let manager = Manager::new().await?;
        let adapter = timeout(CONTROL_TIMEOUT, manager.adapters())
            .await??
            .into_iter()
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No Bluetooth adapter"))?;

        // CoreBluetooth can report Unknown while presenting first-use consent.
        let ready = timeout(Duration::from_secs(18), async {
            loop {
                match timeout(CONTROL_TIMEOUT, adapter.adapter_state()).await?? {
                    CentralState::PoweredOn => return Ok::<_, DeviceError>(()),
                    CentralState::PoweredOff => {
                        return Err(io::Error::other("Bluetooth is turned off").into())
                    }
                    CentralState::Unknown => sleep(Duration::from_millis(250)).await,
                }
            }
        })
        .await;
        ready.map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Bluetooth is unavailable. Check system Bluetooth permissions.",
            )
        })??;

        // Some instruments advertise only a local name: scan without an OS UUID filter.
        timeout(CONTROL_TIMEOUT, adapter.start_scan(ScanFilter::default())).await??;
        sleep(duration).await;
        timeout(CONTROL_TIMEOUT, adapter.stop_scan()).await??;
        let mut advertisements = Vec::new();
        for peripheral in adapter.peripherals().await? {
            if let Some(data) = peripheral.properties().await? {
                advertisements.push(Advertisement {
                    id: peripheral.id().to_string(),
                    name: data.advertisement_name.or(data.local_name),
                    services: data.services,
                });
            }
        }
        Ok((Self { adapter }, advertisements))
    }

    pub async fn open(
        self,
        id: &str,
        service: u128,
        value: u128,
    ) -> Result<GattTransport, DeviceError> {
        let peripheral = self
            .adapter
            .peripherals()
            .await?
            .into_iter()
            .find(|p| p.id().to_string().eq_ignore_ascii_case(id))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "Bluetooth device disappeared")
            })?;

        let mut link = Link {
            peripheral,
            adapter: self.adapter,
            runtime: Handle::current(),
            closed: false,
        };
        let result = timeout(Duration::from_secs(10), async {
            link.peripheral.connect().await?;
            link.peripheral.discover_services().await?;
            link.peripheral
                .characteristics()
                .into_iter()
                .find(|c| {
                    c.service_uuid.as_u128() == service
                        && c.uuid.as_u128() == value
                        && c.properties
                            .contains(CharPropFlags::READ | CharPropFlags::WRITE)
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Acquisition GATT characteristic unavailable",
                    )
                    .into()
                })
        })
        .await;
        match result {
            Ok(Ok(characteristic)) => Ok(GattTransport {
                link,
                characteristic,
            }),
            Ok(Err(error)) => {
                let _ = link.close().await;
                Err(error)
            }
            Err(error) => {
                let _ = link.close().await;
                Err(error.into())
            }
        }
    }

    pub async fn open_upgrade(
        self,
        id: &str,
        service: u128,
        value: u128,
        update: u128,
    ) -> Result<BleUpgradeLink, DeviceError> {
        let peripheral = self
            .adapter
            .peripherals()
            .await?
            .into_iter()
            .find(|p| p.id().to_string().eq_ignore_ascii_case(id))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "Bluetooth device disappeared")
            })?;

        let mut link = Link {
            peripheral,
            adapter: self.adapter,
            runtime: Handle::current(),
            closed: false,
        };
        let result = timeout(Duration::from_secs(10), async {
            link.peripheral.connect().await?;
            link.peripheral.discover_services().await?;
            let chars = link.peripheral.characteristics();
            let rw = CharPropFlags::READ | CharPropFlags::WRITE;
            let update_char = chars
                .iter()
                .find(|c| {
                    c.service_uuid.as_u128() == service
                        && c.uuid.as_u128() == update
                        && c.properties.contains(rw)
                })
                .cloned()
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Wireless App update GATT characteristic unavailable on this firmware",
                    )
                })?;
            let stream_char = chars
                .iter()
                .find(|c| {
                    c.service_uuid.as_u128() == service
                        && c.uuid.as_u128() == APP_STREAM_UUID
                        && c.properties
                            .contains(CharPropFlags::WRITE | CharPropFlags::NOTIFY)
                })
                .cloned();
            let framed = if let Some(characteristic) = stream_char {
                let notifications = link.peripheral.notifications().await?;
                link.peripheral.subscribe(&characteristic).await?;
                Some(FramedAppChannel {
                    characteristic,
                    notifications: Mutex::new(notifications),
                })
            } else {
                None
            };
            let value_char = chars.into_iter().find(|c| {
                c.service_uuid.as_u128() == service
                    && c.uuid.as_u128() == value
                    && c.properties.contains(rw)
            });
            Ok::<_, DeviceError>((value_char, update_char, framed))
        })
        .await;
        match result {
            Ok(Ok((value_char, update_char, framed))) => Ok(BleUpgradeLink {
                link,
                value_char,
                update_char,
                framed,
            }),
            Ok(Err(error)) => {
                let _ = link.close().await;
                Err(error)
            }
            Err(error) => {
                let _ = link.close().await;
                Err(error.into())
            }
        }
    }

    pub async fn open_iap(
        self,
        id: &str,
        service: u128,
        value: u128,
    ) -> Result<BleIapLink, DeviceError> {
        let peripheral = self
            .adapter
            .peripherals()
            .await?
            .into_iter()
            .find(|p| p.id().to_string().eq_ignore_ascii_case(id))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "Bluetooth IAP device disappeared")
            })?;

        let mut link = Link {
            peripheral,
            adapter: self.adapter,
            runtime: Handle::current(),
            closed: false,
        };
        let result = timeout(Duration::from_secs(12), async {
            link.peripheral.connect().await?;
            link.peripheral.discover_services().await?;
            let required = CharPropFlags::READ | CharPropFlags::WRITE | CharPropFlags::INDICATE;
            let characteristic = link
                .peripheral
                .characteristics()
                .into_iter()
                .find(|c| {
                    c.service_uuid.as_u128() == service
                        && c.uuid.as_u128() == value
                        && c.properties.contains(required)
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "BLE IAP recovery GATT characteristic unavailable",
                    )
                })?;
            let result = link.peripheral.characteristics().into_iter().find(|c| {
                c.service_uuid.as_u128() == service
                    && c.uuid.as_u128() == IAP_RESULT_UUID
                    && c.properties.contains(CharPropFlags::NOTIFY)
            });
            let notifications = link.peripheral.notifications().await?;
            link.peripheral.subscribe(&characteristic).await?;
            if let Some(result) = &result {
                link.peripheral.subscribe(result).await?;
            }
            Ok::<_, DeviceError>((characteristic, notifications, result))
        })
        .await;
        match result {
            Ok(Ok((characteristic, notifications, result))) => Ok(BleIapLink {
                link,
                characteristic,
                notifications,
                sequence: 0,
                result,
            }),
            Ok(Err(error)) => {
                let _ = link.close().await;
                Err(error)
            }
            Err(error) => {
                let _ = link.close().await;
                Err(error.into())
            }
        }
    }
}

struct Link {
    peripheral: Peripheral,
    adapter: Adapter,
    runtime: Handle,
    closed: bool,
}

impl Link {
    async fn close(&mut self) -> Result<(), DeviceError> {
        if !self.closed {
            timeout(CONTROL_TIMEOUT, self.peripheral.disconnect()).await??;
            self.closed = true;
        }
        Ok(())
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if !self.closed {
            let peripheral = self.peripheral.clone();
            let adapter = self.adapter.clone();
            self.runtime.spawn(async move {
                let _adapter = adapter;
                let _ = timeout(CONTROL_TIMEOUT, peripheral.disconnect()).await;
            });
        }
    }
}

pub struct GattTransport {
    link: Link,
    characteristic: Characteristic,
}

async fn map_gatt_error(peripheral: &Peripheral, error: btleplug::Error) -> DeviceError {
    match &error {
        btleplug::Error::NotConnected | btleplug::Error::DeviceNotFound => {
            io::Error::new(io::ErrorKind::NotConnected, error.to_string()).into()
        }
        btleplug::Error::TimedOut(_) => {
            io::Error::new(io::ErrorKind::TimedOut, error.to_string()).into()
        }
        _ => {
            if !matches!(peripheral.is_connected().await, Ok(true)) {
                io::Error::new(io::ErrorKind::NotConnected, error.to_string()).into()
            } else {
                error.into()
            }
        }
    }
}

impl Transport for GattTransport {
    fn write<'a>(&'a mut self, bytes: &'a [u8], limit: Duration) -> DeviceTask<'a, ()> {
        Box::pin(async move {
            match timeout(
                limit,
                self.link
                    .peripheral
                    .write(&self.characteristic, bytes, WriteType::WithResponse),
            )
            .await
            {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(map_gatt_error(&self.link.peripheral, error).await),
                Err(_) => {
                    Err(io::Error::new(io::ErrorKind::TimedOut, "Bluetooth write timed out").into())
                }
            }
        })
    }

    fn read(&mut self, limit: Duration) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move {
            match timeout(limit, self.link.peripheral.read(&self.characteristic)).await {
                Ok(Ok(bytes)) => Ok(bytes),
                Ok(Err(error)) => Err(map_gatt_error(&self.link.peripheral, error).await),
                Err(_) => {
                    Err(io::Error::new(io::ErrorKind::TimedOut, "Bluetooth read timed out").into())
                }
            }
        })
    }

    fn close(&mut self) -> DeviceTask<'_, ()> {
        Box::pin(self.link.close())
    }
}

pub struct BleUpgradeLink {
    link: Link,
    value_char: Option<Characteristic>,
    update_char: Characteristic,
    framed: Option<FramedAppChannel>,
}

struct FramedAppChannel {
    characteristic: Characteristic,
    notifications: Mutex<Notifications>,
}

impl BleUpgradeLink {
    pub fn update_block_size(&self) -> usize {
        if self.framed.is_some() {
            1024
        } else {
            236
        }
    }
    pub fn uses_fast_updates(&self) -> bool {
        self.framed.is_some()
    }
    pub async fn wait_restart(&self, limit: Duration) -> Result<(), DeviceError> {
        wait_peripheral_restart(&self.link.peripheral, limit).await
    }
    pub fn has_value_channel(&self) -> bool {
        self.value_char.is_some()
    }

    pub async fn exchange_update(
        &self,
        packet: &[u8],
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        if packet.len() < 4 {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "Short BLE update packet").into(),
            );
        }
        if packet[0] != 1 {
            return Err(io::Error::other("Unsupported App update packet version").into());
        }
        if let Some(framed) = &self.framed {
            let command = packet[1];
            let sequence = u32::from(u16::from_le_bytes([packet[2], packet[3]]));
            if packet.len() - 4 > 1028 {
                return Err(io::Error::other("App update payload too large").into());
            }
            let frame = crate::usb::encode_oiap_frame(command, sequence, &packet[4..]);
            return timeout(limit, async {
                // Serialize a complete command, not just each ATT fragment.
                let mut notifications = framed.notifications.lock().await;
                write_oiap_fragments(
                    &self.link.peripheral,
                    &framed.characteristic,
                    &frame,
                    command == 4,
                )
                .await?;
                let reply = receive_oiap_result(
                    &mut notifications,
                    framed.characteristic.service_uuid,
                    framed.characteristic.uuid,
                    command,
                    sequence,
                    false,
                )
                .await?;
                let mut bytes = packet[..4].to_vec();
                bytes.push(reply.status);
                bytes.extend(reply.data);
                Ok::<_, DeviceError>(bytes)
            })
            .await?;
        }
        timeout(limit, async {
            self.link
                .peripheral
                .write(&self.update_char, packet, WriteType::WithResponse)
                .await?;
            loop {
                let reply = self.link.peripheral.read(&self.update_char).await?;
                if reply.len() >= 5 && reply[..4] == packet[..4] {
                    return Ok(reply);
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await?
    }

    pub async fn close(&mut self) -> Result<(), DeviceError> {
        self.link.close().await
    }

    pub fn value_transport(&self) -> Option<BleValueHandle> {
        self.value_char
            .clone()
            .map(|characteristic| BleValueHandle {
                peripheral: self.link.peripheral.clone(),
                characteristic,
            })
    }
}

pub struct BleValueHandle {
    peripheral: Peripheral,
    characteristic: Characteristic,
}

impl Transport for BleValueHandle {
    fn write<'a>(&'a mut self, bytes: &'a [u8], limit: Duration) -> DeviceTask<'a, ()> {
        Box::pin(async move {
            timeout(
                limit,
                self.peripheral
                    .write(&self.characteristic, bytes, WriteType::WithResponse),
            )
            .await??;
            Ok(())
        })
    }

    fn read(&mut self, limit: Duration) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(
            async move { Ok(timeout(limit, self.peripheral.read(&self.characteristic)).await??) },
        )
    }

    fn close(&mut self) -> DeviceTask<'_, ()> {
        // Owned by BleUpgradeLink; do not disconnect the shared peripheral here.
        Box::pin(async { Ok(()) })
    }
}

pub struct BleIapLink {
    link: Link,
    characteristic: Characteristic,
    notifications: Notifications,
    sequence: u32,
    result: Option<Characteristic>,
}

pub(crate) fn iap_ble_write_chunk_size(mtu: u16) -> usize {
    usize::from(mtu.max(23) - 3).min(244)
}

impl BleIapLink {
    fn next_sequence(&mut self) -> u32 {
        self.sequence = self.sequence.wrapping_add(1);
        if self.sequence == 0 {
            self.sequence = 1;
        }
        self.sequence
    }

    pub fn uses_fast_updates(&self) -> bool {
        self.result.is_some()
    }

    pub async fn exchange(
        &mut self,
        command: u8,
        payload: &[u8],
        limit: Duration,
    ) -> Result<RuntimeReply, DeviceError> {
        if payload.len() > crate::usb::MAX_OIAP_PAYLOAD {
            return Err(io::Error::other("OIAP request exceeds 1040 bytes").into());
        }
        let sequence = self.next_sequence();
        let packet = crate::usb::encode_oiap_frame(command, sequence, payload);
        let deadline = Instant::now() + limit;
        timeout(
            limit,
            write_oiap_fragments(
                &self.link.peripheral,
                &self.characteristic,
                &packet,
                self.result.is_some() && command == 0x12,
            ),
        )
        .await??;
        if let Some(result) = &self.result {
            let remaining = deadline.saturating_duration_since(Instant::now());
            return timeout(
                remaining,
                receive_oiap_result(
                    &mut self.notifications,
                    result.service_uuid,
                    result.uuid,
                    command,
                    sequence,
                    false,
                ),
            )
            .await?;
        }
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let raw = timeout(remaining, self.link.peripheral.read(&self.characteristic)).await??;
            let mut buf = raw;
            while let Some((kind, cmd, status, seq, data)) = crate::usb::parse_oiap_frame(&mut buf)
            {
                if kind == 1 && cmd == command && seq == sequence {
                    return Ok(RuntimeReply { status, data });
                }
            }
            sleep(Duration::from_millis(30)).await;
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("BLE IAP command 0x{command:02x} response timed out"),
        )
        .into())
    }

    /// Send OIAP BOOT (`0x15`) and wait for the confirmed 20-byte GATT indication.
    /// A polled READ response with status=0 is not sufficient proof of indication delivery.
    pub async fn boot_with_indication(&mut self, limit: Duration) -> Result<(), DeviceError> {
        let sequence = self.next_sequence();
        let packet = crate::usb::encode_oiap_frame(0x15, sequence, &[]);
        timeout(limit, async {
            write_oiap_fragments(&self.link.peripheral, &self.characteristic, &packet, false)
                .await?;
            // Never READ here: CoreBluetooth can deliver an indication to the
            // outstanding read instead of the subscription callback.
            receive_boot_result(
                &mut self.notifications,
                self.characteristic.service_uuid,
                self.characteristic.uuid,
                self.result.as_ref().map(|c| c.uuid),
                sequence,
            )
            .await?;
            // Receiving the callback precedes the peripheral receiving the ATT
            // confirmation. Eager disconnect can cancel its RTC boot handoff.
            wait_peripheral_restart(&self.link.peripheral, Duration::from_secs(8)).await
        })
        .await?
    }

    pub async fn close(&mut self) -> Result<(), DeviceError> {
        self.link.close().await
    }
}

async fn write_oiap_fragments(
    peripheral: &Peripheral,
    characteristic: &Characteristic,
    packet: &[u8],
    allow_no_response: bool,
) -> Result<(), DeviceError> {
    let write_type = if allow_no_response
        && characteristic
            .properties
            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
    {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };
    for chunk in packet.chunks(iap_ble_write_chunk_size(peripheral.mtu())) {
        peripheral.write(characteristic, chunk, write_type).await?;
    }
    Ok(())
}

async fn wait_peripheral_restart(
    peripheral: &Peripheral,
    limit: Duration,
) -> Result<(), DeviceError> {
    timeout(limit, async {
        while peripheral.is_connected().await? {
            sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, DeviceError>(())
    })
    .await?
}

async fn receive_oiap_result(
    notifications: &mut Notifications,
    expected_service: Uuid,
    expected_uuid: Uuid,
    command: u8,
    sequence: u32,
    require_empty: bool,
) -> Result<RuntimeReply, DeviceError> {
    let mut buffer = Vec::new();
    while let Some(note) = notifications.next().await {
        if note.service_uuid != expected_service || note.uuid != expected_uuid {
            continue;
        }
        buffer.extend(note.value);
        while let Some((kind, cmd, status, seq, data)) = crate::usb::parse_oiap_frame(&mut buffer) {
            if kind == 1 && cmd == command && seq == sequence && (!require_empty || data.is_empty())
            {
                return Ok(RuntimeReply { status, data });
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "BLE result stream closed before device acknowledgement",
    )
    .into())
}

async fn receive_boot_result(
    notifications: &mut Notifications,
    expected_service: Uuid,
    value_uuid: Uuid,
    result_uuid: Option<Uuid>,
    sequence: u32,
) -> Result<(), DeviceError> {
    let mut value_buffer = Vec::new();
    let mut result_buffer = Vec::new();
    while let Some(note) = notifications.next().await {
        if note.service_uuid != expected_service {
            continue;
        }
        let is_value = note.uuid == value_uuid;
        let buffer = if is_value {
            &mut value_buffer
        } else if Some(note.uuid) == result_uuid {
            &mut result_buffer
        } else {
            continue;
        };
        buffer.extend(note.value);
        while let Some((kind, cmd, status, seq, data)) = crate::usb::parse_oiap_frame(buffer) {
            if kind != 1 || cmd != 0x15 || seq != sequence {
                continue;
            }
            if status != 0 {
                return Err(
                    io::Error::other(format!("BLE IAP BOOT rejected (status {status})")).into(),
                );
            }
            if is_value && data.is_empty() {
                return Ok(());
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "BLE IAP stream closed before BOOT indication",
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iap_ble_chunk_size_respects_mtu_and_cap() {
        assert_eq!(iap_ble_write_chunk_size(0), 20);
        assert_eq!(iap_ble_write_chunk_size(23), 20);
        assert_eq!(iap_ble_write_chunk_size(185), 182);
        assert_eq!(iap_ble_write_chunk_size(247), 244);
        assert_eq!(iap_ble_write_chunk_size(517), 244);
    }
    fn response(command: u8, sequence: u32, status: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = crate::usb::encode_oiap_frame(command, sequence, payload);
        bytes[5] = 1;
        bytes[7] = status;
        let mut crc = crc32fast::Hasher::new();
        crc.update(&bytes[4..16]);
        crc.update(payload);
        bytes[16..20].copy_from_slice(&crc.finalize().to_le_bytes());
        bytes
    }
    fn notes(uuid: Uuid, data: &[u8], chunk: usize) -> Vec<ValueNotification> {
        data.chunks(chunk)
            .map(|value| ValueNotification {
                uuid,
                service_uuid: Uuid::nil(),
                value: value.to_vec(),
            })
            .collect()
    }
    #[tokio::test]
    async fn result_reassembles_mtu23_ignores_wrong_uuid_sequence_and_bad_crc() {
        let uuid = Uuid::from_u128(APP_STREAM_UUID);
        let payload = vec![42; 192];
        let mut events = notes(Uuid::nil(), &response(4, 7, 0, &[]), 20);
        let mut wrong_service = notes(uuid, &response(4, 7, 0, &[]), 20);
        for note in &mut wrong_service {
            note.service_uuid = Uuid::from_u128(123);
        }
        events.extend(wrong_service);
        events.extend(notes(uuid, &response(4, 6, 0, &[]), 20));
        let mut bad = response(4, 7, 0, &payload);
        bad[20] ^= 1;
        events.extend(notes(uuid, &bad, 20));
        events.extend(notes(uuid, &response(4, 7, 2, &payload), 20));
        let mut stream: Notifications = Box::pin(futures_util::stream::iter(events));
        let result = receive_oiap_result(&mut stream, Uuid::nil(), uuid, 4, 7, false)
            .await
            .unwrap();
        assert_eq!(result.status, 2);
        assert_eq!(result.data, payload);
    }
    #[tokio::test]
    async fn boot_needs_empty_value_indication_never_result_success_or_stale_sequence() {
        let value = Uuid::from_u128(0xc0ffee54_494e_5953_5045_434941500002);
        let result = Uuid::from_u128(IAP_RESULT_UUID);
        let mut ignored = notes(result, &response(0x15, 8, 0, &[]), 20);
        ignored.extend(notes(value, &response(0x15, 7, 0, &[]), 20));
        ignored.extend(notes(value, &response(0x15, 8, 0, &[1]), 20));
        let mut incomplete: Notifications = Box::pin(futures_util::stream::iter(ignored.clone()));
        assert!(
            receive_boot_result(&mut incomplete, Uuid::nil(), value, Some(result), 8)
                .await
                .is_err()
        );
        ignored.extend(notes(value, &response(0x15, 8, 0, &[]), 20));
        let mut complete: Notifications = Box::pin(futures_util::stream::iter(ignored));
        receive_boot_result(&mut complete, Uuid::nil(), value, Some(result), 8)
            .await
            .unwrap();
        let mut error: Notifications = Box::pin(futures_util::stream::iter(notes(
            result,
            &response(0x15, 8, 7, &[]),
            20,
        )));
        assert!(
            receive_boot_result(&mut error, Uuid::nil(), value, Some(result), 8)
                .await
                .unwrap_err()
                .to_string()
                .contains("status 7")
        );
    }
    #[tokio::test]
    async fn missing_notification_times_out_without_read_or_replay() {
        let mut stream: Notifications = Box::pin(futures_util::stream::pending());
        assert!(timeout(
            Duration::from_millis(10),
            receive_oiap_result(&mut stream, Uuid::nil(), Uuid::nil(), 4, 1, false)
        )
        .await
        .is_err());
    }
}
