//! USB OIAP v1 framing and exclusive native USB serial access.
use device_core::{Capability, DeviceError, DeviceTask, RuntimeReply, RuntimeTransport};
use serialport::{SerialPort, SerialPortType};
use std::{
    io,
    time::{Duration, Instant},
};

pub const MAX_OIAP_PAYLOAD: usize = 1040;
const MAX_PAYLOAD: usize = MAX_OIAP_PAYLOAD;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbPortInfo {
    pub path: String,
    pub serial_number: Option<String>,
}

pub fn ports() -> Result<Vec<UsbPortInfo>, DeviceError> {
    Ok(serialport::available_ports()?
        .into_iter()
        .filter_map(|port| {
            if cfg!(target_os = "macos") && port.port_name.starts_with("/dev/tty.") {
                return None;
            }
            match port.port_type {
                SerialPortType::UsbPort(info) if info.vid == 0x303a && info.pid == 0x1001 => {
                    Some(UsbPortInfo {
                        path: port.port_name,
                        serial_number: info.serial_number,
                    })
                }
                _ => None,
            }
        })
        .collect())
}

pub fn candidates() -> Result<Vec<String>, DeviceError> {
    Ok(ports()?.into_iter().map(|port| port.path).collect())
}

pub struct UsbLink {
    port: Option<Box<dyn SerialPort>>,
    sequence: u32,
    buffer: Vec<u8>,
}

impl UsbLink {
    pub fn open(path: &str) -> Result<Self, DeviceError> {
        if !candidates()?.iter().any(|candidate| candidate == path) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "TinySpec USB endpoint disappeared",
            )
            .into());
        }
        #[cfg(unix)]
        let builder = serialport::new(path, 115200)
            .timeout(Duration::from_millis(100))
            .preserve_dtr_on_open();
        #[cfg(unix)]
        let port: Box<dyn SerialPort> = {
            use std::os::fd::AsRawFd;
            let port = builder.open_native()?;
            let mut attrs = std::mem::MaybeUninit::<libc::termios>::uninit();
            unsafe {
                if libc::tcgetattr(port.as_raw_fd(), attrs.as_mut_ptr()) != 0 {
                    return Err(io::Error::last_os_error().into());
                }
                let mut attrs = attrs.assume_init();
                attrs.c_cflag &= !libc::HUPCL;
                if libc::tcsetattr(port.as_raw_fd(), libc::TCSANOW, &attrs) != 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            Box::new(port)
        };
        #[cfg(windows)]
        let port = open_windows(path)?;
        #[cfg(not(any(unix, windows)))]
        let port = serialport::new(path, 115200)
            .preserve_dtr_on_open()
            .open()?;
        Ok(Self {
            port: Some(port),
            sequence: 0,
            buffer: Vec::new(),
        })
    }

    pub fn close(&mut self) {
        self.port.take();
        self.buffer.clear();
    }

    /// Exchange an OIAP v1 command/response frame with payloads up to `MAX_PAYLOAD` (1040 bytes).
    pub async fn exchange(
        &mut self,
        command: u8,
        payload: &[u8],
        limit: Duration,
    ) -> Result<RuntimeReply, DeviceError> {
        if payload.len() > MAX_PAYLOAD {
            return Err(io::Error::other("OIAP request exceeds 1040 bytes").into());
        }
        let mut port = self
            .port
            .take()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "USB session closed"))?;
        self.sequence = self.sequence.wrapping_add(1);
        let sequence = self.sequence;
        let mut buffer = std::mem::take(&mut self.buffer);
        let packet = encode(command, sequence, payload);
        let (port, buffer, result) = tokio::task::spawn_blocking(move || {
            let result = (|| -> Result<RuntimeReply, DeviceError> {
                let deadline = Instant::now() + limit;
                port.set_timeout(limit.min(Duration::from_millis(100)))?;
                port.write_all(&packet)?;
                while Instant::now() < deadline {
                    while let Some((kind, cmd, status, seq, data)) = parse(&mut buffer) {
                        if kind == 1 && cmd == command && seq == sequence {
                            return Ok(RuntimeReply { status, data });
                        }
                    }
                    let mut chunk = [0; 2048];
                    match port.read(&mut chunk) {
                        Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(io::Error::new(io::ErrorKind::TimedOut, "USB query timed out").into())
            })();
            (port, buffer, result)
        })
        .await?;
        self.port = Some(port);
        self.buffer = buffer;
        result
    }
}

// ESP32-C3 uses DTR/RTS transitions as reset commands. Preserve both
// modem-control modes when configuring Windows native USB Serial/JTAG.
#[cfg(windows)]
fn open_windows(path: &str) -> Result<Box<dyn SerialPort>, DeviceError> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Devices::Communication::{GetCommState, SetCommState, DCB},
        Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING},
    };
    let wide: Vec<u16> = format!(r"\\.\{path}").encode_utf16().chain([0]).collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let mut port = serialport::COMPort::from_raw_handle(handle);
        let mut state: DCB = std::mem::zeroed();
        state.DCBlength = std::mem::size_of::<DCB>() as u32;
        if GetCommState(handle, &mut state) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        // Native USB reset lines must not be put in automatic RTS toggle mode.
        if (state._bitfield >> 12) & 3 == 3 {
            return Err(io::Error::other("Native USB cannot preserve RTS toggle mode").into());
        }
        // Leave fDtrControl and fRtsControl as read from the device.
        state._bitfield = (state._bitfield & ((3 << 4) | (3 << 12))) | 1;
        state.BaudRate = 115200;
        state.ByteSize = 8;
        state.Parity = 0;
        state.StopBits = 0;
        if SetCommState(handle, &state) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        port.set_timeout(Duration::from_millis(100))?;
        Ok(Box::new(port))
    }
}

pub fn encode_oiap_frame(command: u8, sequence: u32, payload: &[u8]) -> Vec<u8> {
    encode(command, sequence, payload)
}

pub fn parse_oiap_frame(buffer: &mut Vec<u8>) -> Option<(u8, u8, u8, u32, Vec<u8>)> {
    parse(buffer)
}

fn encode(command: u8, sequence: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"OIAP".to_vec();
    bytes.extend([1, 0, command, 0]);
    bytes.extend(sequence.to_le_bytes());
    bytes.extend((payload.len() as u16).to_le_bytes());
    bytes.extend([0, 0]);
    let mut crc = crc32fast::Hasher::new();
    crc.update(&bytes[4..]);
    crc.update(payload);
    bytes.extend(crc.finalize().to_le_bytes());
    bytes.extend(payload);
    bytes
}

fn parse(buffer: &mut Vec<u8>) -> Option<(u8, u8, u8, u32, Vec<u8>)> {
    loop {
        let Some(start) = buffer.windows(4).position(|bytes| bytes == b"OIAP") else {
            buffer.drain(..buffer.len().saturating_sub(3));
            return None;
        };
        buffer.drain(..start);
        if buffer.len() < 20 {
            return None;
        }
        let size = u16::from_le_bytes([buffer[12], buffer[13]]) as usize;
        if buffer[4] != 1 || buffer[5] > 1 || buffer[14..16] != [0, 0] || size > MAX_PAYLOAD {
            buffer.drain(..1);
            continue;
        }
        if buffer.len() < 20 + size {
            return None;
        }
        let mut crc = crc32fast::Hasher::new();
        crc.update(&buffer[4..16]);
        crc.update(&buffer[20..20 + size]);
        if crc.finalize().to_le_bytes() != buffer[16..20] {
            buffer.drain(..1);
            continue;
        }
        let frame = (
            buffer[5],
            buffer[6],
            buffer[7],
            u32::from_le_bytes(buffer[8..12].try_into().unwrap()),
            buffer[20..20 + size].to_vec(),
        );
        buffer.drain(..20 + size);
        return Some(frame);
    }
}

impl RuntimeTransport for UsbLink {
    fn query<'a>(
        &'a mut self,
        command: u8,
        argument: &'a [u8],
        limit: Duration,
    ) -> DeviceTask<'a, RuntimeReply> {
        Box::pin(async move {
            if argument.len() > 100 {
                return Err(io::Error::other("Runtime request exceeds 100 bytes").into());
            }
            self.exchange(command, argument, limit).await
        })
    }

    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Spectrum,
            Capability::Ultraviolet,
            Capability::AmbientLight,
            Capability::Color,
            Capability::Illuminance,
            Capability::Flicker,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oiaps_recover_from_noise_and_bad_crc_across_splits() {
        let request = encode(0x5e, 42, &[1]);
        assert_eq!(
            &request[..16],
            b"OIAP\x01\x00\x5e\x00\x2a\x00\x00\x00\x01\x00\x00\x00"
        );
        assert_eq!(parse(&mut request.clone()), Some((0, 0x5e, 0, 42, vec![1])));
        let mut wrong = request.clone();
        wrong[16] ^= 0x01;
        let mut buffer = b"serial boot noise".to_vec();
        buffer.extend(wrong);
        buffer.extend(&request[..11]);
        assert!(parse(&mut buffer).is_none());
        buffer.extend(&request[11..]);
        assert_eq!(parse(&mut buffer), Some((0, 0x5e, 0, 42, vec![1])));
        assert!(buffer.is_empty());
    }
}
