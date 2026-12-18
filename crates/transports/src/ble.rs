use btleplug::{
    api::{
        Central, CentralState, CharPropFlags, Characteristic, Manager as _, Peripheral as _,
        ScanFilter, WriteType,
    },
    platform::{Adapter, Manager, Peripheral},
};
use device_core::{DeviceError, DeviceTask, Transport};
use std::{io, time::Duration};
use tokio::{
    runtime::Handle,
    time::{sleep, timeout},
};
use uuid::Uuid;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(4);

pub struct Advertisement {
    pub id: String,
    pub name: Option<String>,
    pub services: Vec<Uuid>,
}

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
            .find(|p| p.id().to_string() == id)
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
            .find(|p| p.id().to_string() == id)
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
            let value_char = chars
                .into_iter()
                .find(|c| {
                    c.service_uuid.as_u128() == service
                        && c.uuid.as_u128() == value
                        && c.properties.contains(rw)
                });
            Ok::<_, DeviceError>((value_char, update_char))
        })
        .await;
        match result {
            Ok(Ok((value_char, update_char))) => Ok(BleUpgradeLink {
                link,
                value_char,
                update_char,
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

impl Transport for GattTransport {
    fn write<'a>(&'a mut self, bytes: &'a [u8], limit: Duration) -> DeviceTask<'a, ()> {
        Box::pin(async move {
            timeout(
                limit,
                self.link
                    .peripheral
                    .write(&self.characteristic, bytes, WriteType::WithResponse),
            )
            .await??;
            Ok(())
        })
    }

    fn read(&mut self, limit: Duration) -> DeviceTask<'_, Vec<u8>> {
        Box::pin(async move {
            Ok(timeout(limit, self.link.peripheral.read(&self.characteristic)).await??)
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
}

impl BleUpgradeLink {
    pub fn has_value_channel(&self) -> bool {
        self.value_char.is_some()
    }

    pub async fn exchange_update(
        &self,
        packet: &[u8],
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        if packet.len() < 4 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Short BLE update packet").into());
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
        self.value_char.clone().map(|characteristic| BleValueHandle {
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
        Box::pin(async move {
            Ok(timeout(limit, self.peripheral.read(&self.characteristic)).await??)
        })
    }

    fn close(&mut self) -> DeviceTask<'_, ()> {
        // Owned by BleUpgradeLink; do not disconnect the shared peripheral here.
        Box::pin(async { Ok(()) })
    }
}
