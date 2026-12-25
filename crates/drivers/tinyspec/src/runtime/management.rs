//! Adapt the shared Runtime settings/recorder layout to Studio's existing IPC.
use super::*;

fn words(data: &[u8], expected: usize) -> Result<Vec<u32>, DeviceError> {
    if data.len() != expected * 4 {
        return Err(invalid("Invalid Runtime management length"));
    }
    Ok(data
        .chunks_exact(4)
        .map(|raw| u32::from_le_bytes(raw.try_into().unwrap()))
        .collect())
}
fn encoded(words: impl IntoIterator<Item = u32>) -> Vec<u8> {
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}
fn settings_ipc(data: &[u8]) -> Result<Vec<u8>, DeviceError> {
    let raw = words(data, 25)?;
    if raw[0] != 7 {
        return Err(invalid("Unsupported Runtime settings version"));
    }
    Ok(encoded(
        raw[..9]
            .iter()
            .chain(&raw[19..])
            .chain(&raw[9..19])
            .copied(),
    ))
}
fn recorder_ipc(data: &[u8], cursor: Option<(u32, u32, bool)>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 364 {
        return Err(invalid("Invalid Runtime recorder response"));
    }
    let raw = words(&data[..76], 19)?;
    if raw[12] > 8 {
        return Err(invalid("Invalid Runtime recorder row count"));
    }
    let mut output = vec![
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[7], raw[8], raw[13], raw[9], raw[10],
        raw[11], raw[12],
    ];
    if let Some((batch, row, half)) = cursor {
        let start = if half { 4 } else { 0 };
        let stop = (start + 4).min(raw[12] as usize);
        if start > stop {
            return Err(invalid("Invalid Runtime recorder cursor"));
        }
        if stop < raw[12] as usize {
            output[9..12].copy_from_slice(&[batch, row, 0]);
        }
        output[12] = (stop - start) as u32;
        output.extend_from_slice(&raw[14..19]);
        let mut bytes = encoded(output);
        bytes.extend_from_slice(&data[76 + start * 36..76 + stop * 36]);
        return Ok(bytes);
    }
    Ok(encoded(output))
}

fn encode_wifi_profiles(ssids: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![ssids.len() as u8];
    for ssid in ssids {
        out.push(ssid.len() as u8);
        out.extend_from_slice(ssid);
    }
    out
}

fn validate_rtc(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 56 || data[..4] != 1u32.to_le_bytes() {
        return Err(invalid("Invalid RTC status"));
    }
    let word = |offset| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
    let time = |offset| i64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
    let valid_epoch = |value| (1_577_836_800_000..4_102_444_800_000).contains(&value);
    if word(4) > 1
        || word(8) & !63 != 0
        || !(60..=2_592_000).contains(&word(12))
        // An install-time anchor can make the clock valid before its first sync.
        // Zero last-sync time means "never synchronized", independently of validity.
        || (word(4) == 1 && !valid_epoch(time(16)))
        || (time(24) != 0 && !valid_epoch(time(24)))
        || !matches!(word(52), 0 | 1 | 2 | 4 | 8)
    {
        return Err(invalid("Invalid RTC status fields"));
    }
    Ok(data)
}

fn validate_rtc_timezone(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 4 {
        return Err(invalid("Invalid RTC timezone length"));
    }
    let offset = i32::from_le_bytes(data[..4].try_into().unwrap());
    if !(-720..=840).contains(&offset) {
        return Err(invalid("Invalid RTC timezone offset"));
    }
    Ok(data)
}

fn validate_rtc_enabled(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 1 || data[0] > 1 {
        return Err(invalid("Invalid RTC enabled response"));
    }
    Ok(data)
}

fn validate_ha_monitor(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 3 {
        return Err(invalid("Invalid HA monitor response length"));
    }
    let interval = u16::from_le_bytes([data[0], data[1]]);
    if !(15..=3600).contains(&interval) || data[2] > 1 {
        return Err(invalid("Invalid HA monitor response fields"));
    }
    Ok(data)
}

fn validate_ha_live(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 1 || data[0] > 1 {
        return Err(invalid("Invalid HA live broadcast response"));
    }
    Ok(data)
}

fn validate_mqtt_status_slice(data: &[u8]) -> Result<(), DeviceError> {
    if data.len() != 72 {
        return Err(invalid("Unsupported MQTT configuration response"));
    }
    let valid_flags = match data[0] {
        2 => 7,
        3 => 15,
        _ => return Err(invalid("Unsupported MQTT configuration response")),
    };
    if data[1] > 1 || data[2] > 1 || (data[3] & !valid_flags) != 0 {
        return Err(invalid("Unsupported MQTT configuration response"));
    }
    Ok(())
}

fn validate_mqtt_status(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    validate_mqtt_status_slice(&data)?;
    Ok(data)
}

fn validate_mqtt_diagnostics(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 16 {
        return Err(invalid("Invalid MQTT diagnostics response"));
    }
    Ok(data)
}

fn validate_mqtt_sleep(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 4 || data[0] != 1 || data[1] > 1 {
        return Err(invalid("Unsupported MQTT sleep response; update Runtime"));
    }
    let interval_s = u16::from_le_bytes([data[2], data[3]]);
    if !(15..=3600).contains(&interval_s) {
        return Err(invalid("Unsupported MQTT sleep response; update Runtime"));
    }
    Ok(data)
}

fn validate_connection_status(data: Vec<u8>) -> Result<Vec<u8>, DeviceError> {
    if data.len() != 96
        || data[72] != 1
        || (data[73] & !7) != 0
        || (data[76] & !7) != 0
        || data[77] > 1
    {
        return Err(invalid("Unsupported connection status response"));
    }
    validate_mqtt_status_slice(&data[..72])?;
    Ok(data)
}

impl RuntimeSession {
    async fn rtc_status(&mut self, limit: Duration) -> Result<Vec<u8>, DeviceError> {
        validate_rtc(self.command(0x8c, &[0], limit).await?)
    }

    async fn rtc_sync(
        &mut self,
        source: u32,
        automatic: bool,
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        use std::time::{Instant, SystemTime, UNIX_EPOCH};
        if !supports(&self.bitmap, 0x8c) {
            return Err(invalid("RTC unavailable"));
        }
        if !matches!(source, 1 | 2 | 4) {
            return Err(invalid("Invalid RTC source"));
        }
        let probe_start = Instant::now();
        let status = self.rtc_status(limit).await?;
        let round_trip = probe_start.elapsed();
        let word = |offset| u32::from_le_bytes(status[offset..offset + 4].try_into().unwrap());
        let current = i64::from_le_bytes(status[16..24].try_into().unwrap());
        let previous = i64::from_le_bytes(status[24..32].try_into().unwrap());
        if automatic
            && (word(8) & source == 0
                || (word(4) == 1
                    && current >= previous
                    && current - previous < i64::from(word(12)) * 1000))
        {
            return Ok(status);
        }
        // The host's system clock supplies the reference. A bounded round-trip
        // estimate compensates for transmission delay; OS time accuracy is unknown.
        if round_trip > Duration::from_secs(5) {
            return Err(invalid("RTC sync latency too high"));
        }
        let half_rtt = round_trip.as_millis() as u64 / 2;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let uncertainty = (round_trip.as_millis() as u32).saturating_add(100);
        let mut args = vec![1];
        args.extend((now + half_rtt).to_le_bytes());
        args.extend(uncertainty.to_le_bytes());
        args.extend(source.to_le_bytes());
        validate_rtc(self.command(0x8c, &args, limit).await?)
    }

    pub(super) async fn management(
        &mut self,
        request: ManagementRequest,
        limit: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        use ManagementRequest::*;
        match request {
            Capabilities => {
                let settings = supports(&self.bitmap, 0x67) && supports(&self.bitmap, 0x81);
                let recorder = supports(&self.bitmap, 0x82);
                let power = supports(&self.bitmap, 0x65);
                let mut uv_flags = 0;
                if settings && supports(&self.bitmap, 0x50) {
                    if let Ok(board) = self.command(0x50, &[], limit).await {
                        if let Ok(board) = words(&board, 9) {
                            if board[0] == 1 && board[8] <= 1 {
                                uv_flags = 32 | (board[8] << 4);
                            }
                        }
                    }
                }
                Ok(encoded([
                    u32::from(settings)
                        | (u32::from(recorder) << 1)
                        | (u32::from(power) << 2)
                        | (u32::from(supports(&self.bitmap, 0x86)) << 3)
                        | uv_flags
                        | (u32::from(supports(&self.bitmap, 0x8d)) << 6)
                        | (u32::from(supports(&self.bitmap, 0x8e)) << 7)
                        | (u32::from(supports(&self.bitmap, 0x8f)) << 8)
                        | (u32::from(supports(&self.bitmap, 0x90)) << 9)
                        | (u32::from(supports(&self.bitmap, 0x91)) << 10),
                    if settings { 7 } else { 0 },
                    u32::from(recorder),
                ]))
            }
            RtcStatus => {
                if !supports(&self.bitmap, 0x8c) {
                    return Ok(Vec::new());
                }
                self.rtc_status(limit).await
            }
            RtcConfigure { sources, interval } => {
                if !supports(&self.bitmap, 0x8c) {
                    return Err(invalid("RTC unavailable"));
                }
                if sources & !63 != 0 || !(60..=2_592_000).contains(&interval) {
                    return Err(invalid("Invalid RTC configuration"));
                }
                let mut args = vec![2];
                args.extend(encoded([sources, interval]));
                validate_rtc(self.command(0x8c, &args, limit).await?)
            }
            RtcSync { source, automatic } => self.rtc_sync(source, automatic, limit).await,
            RtcTimezone(offset) => {
                if !supports(&self.bitmap, 0x8c) {
                    return if offset.is_none() {
                        Ok(Vec::new())
                    } else {
                        Err(invalid("RTC unavailable"))
                    };
                }
                if let Some(minutes) = offset {
                    if !(-720..=840).contains(&minutes) {
                        return Err(invalid("Invalid RTC timezone offset"));
                    }
                    let mut args = vec![3];
                    args.extend(minutes.to_le_bytes());
                    validate_rtc_timezone(self.command(0x8c, &args, limit).await?)
                } else {
                    let reply = self.link.query(0x8c, &[3], limit).await?;
                    if matches!(reply.status, 4 | 5) {
                        return Ok(Vec::new());
                    }
                    validate_rtc_timezone(checked(reply)?)
                }
            }
            RtcEnabled(enabled) => {
                if !supports(&self.bitmap, 0x8c) {
                    return if enabled.is_none() {
                        Ok(Vec::new())
                    } else {
                        Err(invalid("RTC unavailable"))
                    };
                }
                if let Some(flag) = enabled {
                    let expected = u8::from(flag);
                    let data = validate_rtc_enabled(
                        self.command(0x8c, &[5, expected], limit).await?,
                    )?;
                    if data[0] != expected {
                        return Err(invalid("Unexpected RTC switch state"));
                    }
                    Ok(data)
                } else {
                    let reply = self.link.query(0x8c, &[5], limit).await?;
                    if matches!(reply.status, 4 | 5) {
                        return Ok(Vec::new());
                    }
                    validate_rtc_enabled(checked(reply)?)
                }
            }
            ReadPower => {
                let data = self.command(0x65, &[], limit).await?;
                if data.len() != 20 {
                    return Err(invalid("Invalid Runtime power response"));
                }
                Ok(data[..16].to_vec())
            }
            ReadSettings => settings_ipc(&self.command(0x67, &[], limit).await?),
            ResetSettings => settings_ipc(&self.command(0x81, &[], limit).await?),
            SetField(field, value) => {
                let mut settings = words(&self.command(0x67, &[], limit).await?, 25)?;
                if settings[0] != 7 || field > 13 {
                    return Err(invalid("Invalid Runtime settings field"));
                }
                let index = if field < 8 { field + 1 } else { field + 11 } as usize;
                settings[index] = value;
                settings_ipc(&self.command(0x81, &encoded(settings), limit).await?)
            }
            PageOrder(order) => {
                if !supports(&self.bitmap, 0x8d) {
                    return Err(invalid("Full page order unavailable on this firmware"));
                }
                let valid_order = |ids: &[u8]| {
                    ids.len() == 13 && (0..13).all(|id| ids.contains(&id))
                };
                if order.as_deref().is_some_and(|ids| !valid_order(ids)) {
                    return Err(invalid("Invalid full page order"));
                }
                let reply = self.command(0x8d, order.as_deref().unwrap_or(&[]), limit).await?;
                if !valid_order(&reply) {
                    return Err(invalid("Invalid full page order response"));
                }
                Ok(reply)
            }
            SetPageOrder(order) => {
                let mut settings = words(&self.command(0x67, &[], limit).await?, 25)?;
                if settings[0] != 7 || order.len() != 10 {
                    return Err(invalid("Invalid Runtime page order"));
                }
                for (word, id) in settings[9..19].iter_mut().zip(order) {
                    *word = u32::from(id);
                }
                settings_ipc(&self.command(0x81, &encoded(settings), limit).await?)
            }
            RecorderStatus => recorder_ipc(&self.command(0x82, &[0], limit).await?, None),
            ConfigureRecorder(interval, flush) => {
                let mut args = vec![1];
                args.extend(encoded([interval, flush]));
                recorder_ipc(&self.command(0x82, &args, limit).await?, None)
            }
            ReadRecorder {
                batch,
                row,
                second_half,
            } => {
                let mut args = vec![3];
                args.extend(encoded([batch, row]));
                recorder_ipc(
                    &self.command(0x82, &args, limit).await?,
                    Some((batch, row, second_half)),
                )
            }
            ReadRecorderFull { batch, row } => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x82) {
                    return Err(invalid("Recorder unavailable"));
                }
                let mut args = vec![3];
                args.extend(encoded([batch, row]));
                let data = self.command(0x82, &args, limit).await?;
                if data.len() != 364 {
                    return Err(invalid("Invalid Runtime recorder response"));
                }
                let raw = words(&data[..76], 19)?;
                if raw[12] > 8 || raw[11] > 1 {
                    return Err(invalid("Invalid Runtime recorder page header"));
                }
                Ok(data)
            }
            ReadPlantRecorder { batch, row } => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x82) {
                    return Err(invalid("Recorder unavailable"));
                }
                let mut args = vec![5];
                args.extend(encoded([batch, row]));
                let data = self.command(0x82, &args, limit).await?;
                if data.len() != 364 {
                    return Err(invalid("Invalid Runtime PPFD recorder response"));
                }
                let header = words(&data[..76], 19)?;
                if header[0] != 60
                    || header[1] != 1
                    || header[12] > 8
                    || header[11] > 1
                    || (header[12] > 0 && (header[16] != 60 || header[17] != 0))
                {
                    return Err(invalid("Invalid PPFD recorder page"));
                }
                Ok(data)
            }
            StartPlantRecorder => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x82) {
                    return Err(invalid("Recorder unavailable"));
                }
                self.command(0x82, &[4], limit).await
            }
            PrepareRecorder => {
                if !supports(&self.bitmap, 0x82) {
                    return Err(invalid("Recorder unavailable"));
                }
                Ok(Vec::new())
            }
            StartRecorder => self.command(0x82, &[2], limit).await,
            HaMonitorStatus => {
                if !supports(&self.bitmap, 0x8e) {
                    return Err(invalid("HA monitor unavailable"));
                }
                validate_ha_monitor(self.command(0x8e, &[], limit).await?)
            }
            HaMonitorConfigure(interval_s) => {
                if !supports(&self.bitmap, 0x8e) {
                    return Err(invalid("HA monitor unavailable"));
                }
                if !(15..=3600).contains(&interval_s) {
                    return Err(invalid("HA monitor interval must be 15..3600 seconds"));
                }
                validate_ha_monitor(
                    self.command(0x8e, &interval_s.to_le_bytes(), limit).await?,
                )
            }
            HaMonitorSetArmed(armed) => {
                if !supports(&self.bitmap, 0x8e) {
                    return Err(invalid("HA monitor unavailable"));
                }
                validate_ha_monitor(self.command(0x8e, &[u8::from(armed)], limit).await?)
            }
            HaLiveStatus => {
                if !supports(&self.bitmap, 0x8f) {
                    return Err(invalid("HA live broadcast unavailable"));
                }
                validate_ha_live(self.command(0x8f, &[], limit).await?)
            }
            HaLiveSet(enabled) => {
                if !supports(&self.bitmap, 0x8f) {
                    return Err(invalid("HA live broadcast unavailable"));
                }
                validate_ha_live(self.command(0x8f, &[u8::from(enabled)], limit).await?)
            }
            MqttStatus => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                validate_mqtt_status(self.command(0x90, &[], limit).await?)
            }
            MqttConfigure {
                broker,
                port,
                interval_s,
                username,
                password,
                ca_pem,
                compact,
                tls,
            } => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                if broker.is_empty() || port == 0 || !(5..=3600).contains(&interval_s) {
                    return Err(invalid("Supply broker, port 1..65535 and interval 5..3600"));
                }
                if !broker
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                {
                    return Err(invalid("Broker must be an ASCII hostname or IPv4 address"));
                }
                let broker_bytes = broker.as_bytes();
                let user_bytes = username.as_bytes();
                let pass_bytes = password.as_bytes();
                if broker_bytes.len() > 63
                    || user_bytes.len() > 31
                    || pass_bytes.len() > 63
                    || broker_bytes.contains(&0)
                    || user_bytes.contains(&0)
                    || pass_bytes.contains(&0)
                {
                    return Err(invalid("MQTT field too long or contains NUL"));
                }
                if tls
                    && (ca_pem.is_empty()
                        || ca_pem.len() > 2047
                        || !ca_pem
                            .windows(b"BEGIN CERTIFICATE".len())
                            .any(|w| w == b"BEGIN CERTIFICATE"))
                {
                    return Err(invalid("CA must be PEM bytes, at most 2047 bytes"));
                }
                let current = validate_mqtt_status(self.command(0x90, &[], limit).await?)?;
                if !tls && current[0] < 3 {
                    return Err(invalid(
                        "Firmware lacks TCP MQTT support; update Runtime",
                    ));
                }
                let _ = self.command(0x90, &[0x05, 0], limit).await?;
                for (tag, field) in [(1u8, broker_bytes), (2u8, user_bytes), (3u8, pass_bytes)] {
                    let mut payload = Vec::with_capacity(1 + field.len());
                    payload.push(tag);
                    payload.extend_from_slice(field);
                    let _ = self.command(0x90, &payload, limit).await?;
                }
                let mut port_interval = Vec::with_capacity(5);
                port_interval.push(0x04);
                port_interval.extend_from_slice(&port.to_le_bytes());
                port_interval.extend_from_slice(&interval_s.to_le_bytes());
                let _ = self.command(0x90, &port_interval, limit).await?;
                let mut last = self
                    .command(0x90, &[0x09, u8::from(compact)], limit)
                    .await?;
                if current[0] >= 3 {
                    last = self.command(0x90, &[0x0a, u8::from(tls)], limit).await?;
                }
                if tls {
                    let total = ca_pem.len() as u16;
                    for (index, chunk) in ca_pem.chunks(95).enumerate() {
                        let offset = (index * 95) as u16;
                        let mut payload = Vec::with_capacity(5 + chunk.len());
                        payload.push(0x07);
                        payload.extend_from_slice(&total.to_le_bytes());
                        payload.extend_from_slice(&offset.to_le_bytes());
                        payload.extend_from_slice(chunk);
                        last = self.command(0x90, &payload, limit).await?;
                    }
                }
                validate_mqtt_status(last)
            }
            MqttSetEnabled(enabled) => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                validate_mqtt_status(self.command(0x90, &[0x05, u8::from(enabled)], limit).await?)
            }
            MqttSetMode { compact } => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                validate_mqtt_status(self.command(0x90, &[0x09, u8::from(compact)], limit).await?)
            }
            MqttReset => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                validate_mqtt_status(self.command(0x90, &[0x06], limit).await?)
            }
            MqttDiagnostics => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                validate_mqtt_diagnostics(self.command(0x90, &[0x08], limit).await?)
            }
            MqttSleepStatus => {
                if !supports(&self.bitmap, 0x90) {
                    return Ok(Vec::new());
                }
                let reply = self.link.query(0x90, &[0x0b], limit).await?;
                if matches!(reply.status, 4 | 5) {
                    return Ok(Vec::new());
                }
                validate_mqtt_sleep(checked(reply)?)
            }
            MqttSleepConfigure {
                enabled,
                interval_s,
            } => {
                if !supports(&self.bitmap, 0x90) {
                    return Err(invalid("MQTT configuration unavailable"));
                }
                if !(15..=3600).contains(&interval_s) {
                    return Err(invalid("Supply sleep interval 15..3600"));
                }
                let [lo, hi] = interval_s.to_le_bytes();
                let expected = u8::from(enabled);
                let data = validate_mqtt_sleep(
                    self.command(0x90, &[0x0b, expected, lo, hi], limit).await?,
                )?;
                if data[1] != expected || u16::from_le_bytes([data[2], data[3]]) != interval_s {
                    return Err(invalid("Unexpected MQTT sleep configuration state"));
                }
                Ok(data)
            }
            ConnectionStatus => {
                if !supports(&self.bitmap, 0x91) {
                    return Err(invalid("Unified connection status unavailable"));
                }
                validate_connection_status(self.command(0x91, &[], limit).await?)
            }
            ConnectionSet { link, compact } => {
                if !supports(&self.bitmap, 0x91)
                    || !supports(&self.bitmap, 0x90)
                    || !supports(&self.bitmap, 0x8f)
                {
                    return Err(invalid("Unified connection configuration unavailable"));
                }
                if link > 2 {
                    return Err(invalid("Invalid connection link target"));
                }
                let before = validate_connection_status(self.command(0x91, &[], limit).await?)?;
                if link == 2 {
                    let broker_empty = before[8..72].first().copied().unwrap_or(0) == 0;
                    let tls = (before[3] & 8) == 0;
                    let ca_saved = (before[3] & 2) != 0;
                    if broker_empty || (tls && !ca_saved) {
                        return Err(invalid("Configure the MQTT broker and CA first"));
                    }
                }
                let _ = self.command(0x90, &[0x05, 0], limit).await?;
                let _ = self
                    .command(0x90, &[0x09, u8::from(compact)], limit)
                    .await?;
                let _ = self
                    .command(0x8f, &[u8::from(link == 1 && compact)], limit)
                    .await?;
                if link == 2 {
                    let _ = self.command(0x90, &[0x05, 1], limit).await?;
                }
                let target_page = if link == 1 { 6u8 } else { 0u8 };
                let _ = self.command(0x68, &[target_page], limit).await?;
                Ok(vec![1, link, u8::from(compact), 1])
            }
            ReadWifiProfiles => {
                if let Some(ssids) = self.link.list_saved_wifi_http(limit).await? {
                    return Ok(encode_wifi_profiles(&ssids));
                }
                let response = self.link.query(0x80, &[0xff], limit).await?;
                if response.status == 0 {
                    return Ok(response.data);
                }
                // Older Runtime firmware over USB & BLE does not list SSIDs via 0x80 [0xff]
                // and rejects it with status 4. Fall back to empty 0x80 query (0/1 saved indicator),
                // tagged with 0xfe so the UI distinguishes summary mode from an enumerated list.
                if response.status == 4 {
                    let saved = self.command(0x80, &[], limit).await?;
                    if saved.len() != 1 {
                        return Err(invalid("Invalid Wi-Fi credential status response"));
                    }
                    return Ok(vec![0xfe, saved[0]]);
                }
                checked(response)
            }
            ReadWifiStatus => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x85) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Wi-Fi station status unavailable",
                    )
                    .into());
                }
                let data = self.command(0x85, &[0], limit).await?;
                if data.len() != 112 {
                    return Err(invalid("Invalid Runtime Wi-Fi status response"));
                }
                Ok(data)
            }
            WifiScan(index) => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x86) {
                    return Err(invalid("Wi-Fi scanning unavailable on this firmware"));
                }
                if index.is_some_and(|index| index >= 16) {
                    return Err(invalid("Invalid Wi-Fi scan result index"));
                }
                let args: Vec<u8> = index.into_iter().collect();
                let data = self.command(0x86, &args, limit).await?;
                if data.len() != if index.is_some() { 112 } else { 0 } {
                    return Err(invalid("Invalid Runtime Wi-Fi scan response"));
                }
                Ok(data)
            }
            FlashPagePreference(value) => {
                if self.bitmap.is_empty() || supports(&self.bitmap, 0x88) {
                    let mut args = vec![3];
                    args.extend(value.map(u8::from));
                    let reply = self.link.query(0x88, &args, limit).await?;
                    if !matches!(reply.status, 4 | 5) {
                        let data = checked(reply)?;
                        if !matches!(data.as_slice(), [0 | 1]) {
                            return Err(invalid("Invalid flash page preference response"));
                        }
                        return Ok(data);
                    }
                }
                let saved = self.link.flash_page_preference(value, limit).await?;
                Ok(saved.map(u8::from).into_iter().collect())
            }
            ForgetWifi => self.command(0x80, &[0], limit).await,
            SaveWifiProfile { ssid, mut password } => {
                if ssid.is_empty()
                    || ssid.len() > 32
                    || ssid.contains(&0)
                    || password.len() > 63
                    || (!password.is_empty() && password.len() < 8)
                    || !password.iter().all(|byte| (32..=126).contains(byte))
                {
                    return Err(invalid("Invalid Wi-Fi SSID or password"));
                }
                let mut data = vec![ssid.len() as u8];
                data.extend(ssid);
                data.extend_from_slice(&password);
                password.fill(0);
                let result = self.link.query(0x80, &data, limit).await;
                data.fill(0);
                let response = result?;
                if response.status == 6 {
                    return Err(io::Error::other(
                        "Three Wi-Fi profiles saved. Remove one before adding another.",
                    )
                    .into());
                }
                if response.status == 7 {
                    return Err(io::Error::other(
                        "Could not save Wi-Fi profile (3 networks may already be saved, or an update is active).",
                    )
                    .into());
                }
                checked(response)
            }
            RemoveWifiProfile(ssid) => {
                if ssid.is_empty() {
                    return self.command(0x80, &[0], limit).await;
                }
                if ssid.len() > 32 || ssid.contains(&0) {
                    return Err(invalid("Invalid Wi-Fi SSID"));
                }
                if let Some(remaining) = self.link.delete_saved_wifi_http(&ssid, limit).await? {
                    return Ok(encode_wifi_profiles(&remaining));
                }
                let mut data = vec![0xfe, ssid.len() as u8];
                data.extend(ssid);
                self.command(0x80, &data, limit).await
            }
            ConnectSavedWifi => self.command(0x85, &[1], limit).await,
            FlashControl { op, config } => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x83) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Flash measurement command unavailable on this firmware",
                    )
                    .into());
                }
                if op > 4 {
                    return Err(invalid("Invalid flash control operation"));
                }
                let mut args = vec![op];
                if op == 4 {
                    let Some(bytes) = config else {
                        return Err(invalid("Flash configure requires 92-byte config payload"));
                    };
                    if bytes.len() != 92 {
                        return Err(invalid("Invalid flash config length"));
                    }
                    args.extend(bytes);
                } else if config.as_ref().is_some_and(|bytes| !bytes.is_empty()) {
                    return Err(invalid("Unexpected flash config payload"));
                }
                let data = self.command(0x83, &args, limit).await?;
                if data.len() != 60 {
                    return Err(invalid("Invalid Runtime flash reading length"));
                }
                Ok(data)
            }
            DisplayPreference { kind, value } => {
                if !self.bitmap.is_empty() && !supports(&self.bitmap, 0x88) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Display preference command unavailable on this firmware",
                    )
                    .into());
                }
                if kind > 2 {
                    return Err(invalid("Invalid display preference kind"));
                }
                let mut args = vec![kind];
                if let Some(val) = value {
                    let max = if kind == 1 { 21 } else { 1 };
                    if val > max {
                        return Err(invalid("Invalid display preference value"));
                    }
                    args.push(val);
                }
                let data = self.command(0x88, &args, limit).await?;
                if data.len() != 1 || data[0] > if kind == 1 { 21 } else { 1 } {
                    return Err(invalid("Invalid display preference response"));
                }
                Ok(data)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtc_shared_status_fixture_and_unknown_version() {
        let fixture = include_bytes!("../../../../../tests/fixtures/protocol/tinyspec-rtc-v1.bin");
        let data = validate_rtc(fixture.to_vec()).unwrap();
        assert_eq!(i64::from_le_bytes(data[32..40].try_into().unwrap()), -23);
        assert_eq!(i32::from_le_bytes(data[40..44].try_into().unwrap()), -101);
        let mut longer_interval = data.clone();
        longer_interval[12..16].copy_from_slice(&2_592_000u32.to_le_bytes());
        assert!(validate_rtc(longer_interval.clone()).is_ok());
        longer_interval[12..16].copy_from_slice(&2_592_001u32.to_le_bytes());
        assert!(validate_rtc(longer_interval).is_err());
        let mut boot_ntp = data.clone();
        boot_ntp[8..12].copy_from_slice(&63u32.to_le_bytes());
        assert!(validate_rtc(boot_ntp.clone()).is_ok());
        boot_ntp[8..12].copy_from_slice(&64u32.to_le_bytes());
        assert!(validate_rtc(boot_ntp).is_err());
        let mut unknown_version = data;
        unknown_version[0] = 2;
        assert!(validate_rtc(unknown_version).is_err());
        assert!(validate_rtc(fixture[..55].to_vec()).is_err());
    }

    #[test]
    fn rtc_install_anchor_before_first_sync() {
        let mut data = include_bytes!("../../../../../tests/fixtures/protocol/tinyspec-rtc-v1.bin").to_vec();
        data[4..8].copy_from_slice(&1u32.to_le_bytes());
        data[24..32].fill(0);
        data[32..40].copy_from_slice(&i64::MIN.to_le_bytes());
        data[52..56].fill(0);
        assert!(validate_rtc(data.clone()).is_ok());
        data[24..32].copy_from_slice(&1i64.to_le_bytes());
        assert!(validate_rtc(data.clone()).is_err());
        data[24..32].fill(0);
        data[16..24].fill(0);
        assert!(validate_rtc(data).is_err());
    }

    #[tokio::test]
    async fn complete_page_order_uses_discovered_command_and_validates_permutations() {
        struct OrderLink;
        impl RuntimeTransport for OrderLink {
            fn query<'a>(&'a mut self, command: u8, args: &'a [u8], _: Duration)
                -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x8d);
                    let data = if args.is_empty() { (0..13).collect() } else { args.to_vec() };
                    Ok(RuntimeReply { status: 0, data })
                })
            }
            fn capabilities(&self) -> &[Capability] { &[] }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(), serial_number: None, firmware_version: None,
                protocol_version: 1,
            },
            link: Box::new(OrderLink), capabilities: vec![], bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session.management(ManagementRequest::PageOrder(None), limit).await.is_err());
        session.bitmap[0x8d / 8] |= 1 << (0x8d % 8);
        let caps = session.management(ManagementRequest::Capabilities, limit).await.unwrap();
        assert_ne!(words(&caps, 3).unwrap()[0] & 64, 0);
        let default: Vec<u8> = (0..13).collect();
        assert_eq!(session.management(ManagementRequest::PageOrder(None), limit).await.unwrap(), default);
        let desired = vec![11, 10, 12, 9, 0, 3, 6, 1, 8, 2, 7, 5, 4];
        assert_eq!(session.management(ManagementRequest::PageOrder(Some(desired.clone())), limit).await.unwrap(), desired);
        assert!(session.management(ManagementRequest::PageOrder(Some(vec![0; 13])), limit).await.is_err());
    }

    #[tokio::test]
    async fn rtc_capabilities_config_and_due_sync() {
        use std::collections::VecDeque;
        use std::time::{SystemTime, UNIX_EPOCH};
        fn status(valid: bool, mask: u32, elapsed: i64) -> Vec<u8> {
            let mut data = vec![0; 56];
            let reference = 1_800_000_000_000i64;
            data[..16].copy_from_slice(&encoded([1, u32::from(valid), mask, 60]));
            data[16..24].copy_from_slice(&(reference + elapsed).to_le_bytes());
            data[24..32].copy_from_slice(&reference.to_le_bytes());
            data
        }
        struct RtcLink(VecDeque<(u8, Vec<u8>)>);
        impl RuntimeTransport for RtcLink {
            fn query<'a>(
                &'a mut self,
                command: u8,
                args: &'a [u8],
                _: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x8c);
                    let (op, reply) = self.0.pop_front().expect("unexpected RTC request");
                    assert_eq!(args[0], op);
                    match op {
                        0 => assert_eq!(args, [0]),
                        1 => {
                            assert_eq!(args.len(), 17);
                            let now = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap()
                                .as_millis() as i64;
                            let reference = i64::from_le_bytes(args[1..9].try_into().unwrap());
                            assert!((reference - now).abs() < 5000);
                            assert_eq!(u32::from_le_bytes(args[13..17].try_into().unwrap()), 2);
                        }
                        2 => assert_eq!(args, [2, 26, 0, 0, 0, 60, 0, 0, 0]),
                        _ => unreachable!(),
                    }
                    Ok(RuntimeReply {
                        status: 0,
                        data: reply,
                    })
                })
            }
            fn capabilities(&self) -> &[Capability] {
                &[]
            }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: None,
                protocol_version: 1,
            },
            link: Box::new(RtcLink(VecDeque::from([
                (0, status(false, 1, 0)), // automatic BLE is disabled
                (2, status(true, 26, 0)),
                (0, status(true, 26, 2000)),  // not due
                (0, status(true, 26, 60000)), // due
                (1, status(true, 26, 0)),
                (0, status(true, 26, 0)), // manual ignores interval
                (1, status(true, 26, 0)),
            ]))),
            capabilities: vec![],
            bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session
            .management(ManagementRequest::RtcStatus, limit)
            .await
            .unwrap()
            .is_empty());
        assert!(session
            .management(
                ManagementRequest::RtcConfigure {
                    sources: 10,
                    interval: 60
                },
                limit
            )
            .await
            .is_err());
        session.bitmap[0x8c / 8] |= 1 << (0x8c % 8);
        let auto = ManagementRequest::RtcSync {
            source: 2,
            automatic: true,
        };
        assert_eq!(
            session.management(auto.clone(), limit).await.unwrap(),
            status(false, 1, 0)
        );
        assert!(session
            .management(
                ManagementRequest::RtcConfigure {
                    sources: 64,
                    interval: 60
                },
                limit
            )
            .await
            .is_err());
        assert_eq!(
            session
                .management(
                    ManagementRequest::RtcConfigure {
                        sources: 26,
                        interval: 60
                    },
                    limit
                )
                .await
                .unwrap(),
            status(true, 26, 0)
        );
        assert_eq!(
            session.management(auto.clone(), limit).await.unwrap(),
            status(true, 26, 2000)
        );
        assert_eq!(
            session.management(auto, limit).await.unwrap(),
            status(true, 26, 0)
        );
        assert_eq!(
            session
                .management(
                    ManagementRequest::RtcSync {
                        source: 2,
                        automatic: false
                    },
                    limit
                )
                .await
                .unwrap(),
            status(true, 26, 0)
        );
        assert!(validate_rtc(vec![0; 55]).is_err());
        let mut malformed = status(true, 10, 0);
        malformed[12] = 0;
        assert!(validate_rtc(malformed).is_err());
    }

    #[test]
    fn settings_map_wire_order_to_existing_ui_fields() {
        let mut input: Vec<u32> = (0..25).collect();
        input[0] = 7;
        let output = words(&settings_ipc(&encoded(input)).unwrap(), 25).unwrap();
        assert_eq!(output[0], 7);
        assert_eq!(&output[1..9], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&output[9..15], &[19, 20, 21, 22, 23, 24]);
        assert_eq!(&output[15..], &[9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
    }

    #[tokio::test]
    async fn plant_recorder_preserves_wire_rows_and_dispatches_start() {
        struct PlantLink {
            empty_page: bool,
        }
        impl RuntimeTransport for PlantLink {
            fn query<'a>(&'a mut self, command: u8, args: &'a [u8], _: Duration)
                -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x82);
                    let data = if args == [4] {
                        Vec::new()
                    } else if self.empty_page {
                        assert_eq!(args, &[5, 0, 0, 0, 0, 0, 0, 0, 0]);
                        let mut hdr = vec![0u32; 19];
                        hdr[0] = 60;
                        hdr[1] = 1;
                        hdr[5] = 100;
                        hdr[8] = 6000;
                        hdr[11] = 1;
                        let mut page = encoded(hdr);
                        page.resize(364, 0);
                        page
                    } else {
                        assert_eq!(args, &[5, 2, 0, 0, 0, 16, 0, 0, 0]);
                        include_bytes!("../../../../../tests/fixtures/protocol/tinyspec-plant-recorder-v1.bin").to_vec()
                    };
                    Ok(RuntimeReply { status: 0, data })
                })
            }
            fn capabilities(&self) -> &[Capability] { &[] }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity { model: "TinySpec".into(), serial_number: None, firmware_version: None, protocol_version: 1 },
            link: Box::new(PlantLink { empty_page: false }), capabilities: vec![], bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session.management(ManagementRequest::ReadPlantRecorder { batch: 2, row: 16 }, limit).await.is_err());
        assert!(session.management(ManagementRequest::StartPlantRecorder, limit).await.is_err());
        session.bitmap[0x82 / 8] |= 1 << (0x82 % 8);
        let data = session.management(ManagementRequest::ReadPlantRecorder { batch: 2, row: 16 }, limit).await.unwrap();
        assert_eq!(data.len(), 364);
        assert_eq!(words(&data[76..112], 9).unwrap()[2..4], [7, 1]);
        assert!(session.management(ManagementRequest::StartPlantRecorder, limit).await.unwrap().is_empty());

        let mut empty_session = RuntimeSession {
            identity: DeviceIdentity { model: "TinySpec".into(), serial_number: None, firmware_version: None, protocol_version: 1 },
            link: Box::new(PlantLink { empty_page: true }), capabilities: vec![], bitmap: session.bitmap.clone(),
        };
        let empty = empty_session.management(ManagementRequest::ReadPlantRecorder { batch: 0, row: 0 }, limit).await.unwrap();
        assert_eq!(empty.len(), 364);
        assert_eq!(words(&empty[..76], 19).unwrap()[12], 0);
    }

    #[tokio::test]
    async fn rtc_timezone_reads_writes_validates_and_falls_back_on_status_4() {
        use std::collections::VecDeque;
        struct TzLink(VecDeque<RuntimeReply>);
        impl RuntimeTransport for TzLink {
            fn query<'a>(&'a mut self, command: u8, args: &'a [u8], _: Duration)
                -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x8c);
                    assert_eq!(args[0], 3);
                    Ok(self.0.pop_front().expect("unexpected tz request"))
                })
            }
            fn capabilities(&self) -> &[Capability] { &[] }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity { model: "TinySpec".into(), serial_number: None, firmware_version: None, protocol_version: 1 },
            link: Box::new(TzLink(VecDeque::from([
                RuntimeReply { status: 4, data: Vec::new() },
                RuntimeReply { status: 0, data: 480i32.to_le_bytes().to_vec() },
                RuntimeReply { status: 0, data: (-300i32).to_le_bytes().to_vec() },
            ]))),
            capabilities: vec![],
            bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session.management(ManagementRequest::RtcTimezone(None), limit).await.unwrap().is_empty());
        assert!(session.management(ManagementRequest::RtcTimezone(Some(480)), limit).await.is_err());
        session.bitmap[0x8c / 8] |= 1 << (0x8c % 8);
        assert!(session.management(ManagementRequest::RtcTimezone(None), limit).await.unwrap().is_empty());
        assert_eq!(session.management(ManagementRequest::RtcTimezone(None), limit).await.unwrap(), 480i32.to_le_bytes());
        assert_eq!(session.management(ManagementRequest::RtcTimezone(Some(-300)), limit).await.unwrap(), (-300i32).to_le_bytes());
        assert!(session.management(ManagementRequest::RtcTimezone(Some(-721)), limit).await.is_err());
        assert!(session.management(ManagementRequest::RtcTimezone(Some(841)), limit).await.is_err());
    }

    #[tokio::test]
    async fn rtc_enabled_reads_writes_and_falls_back_on_legacy() {
        use std::collections::VecDeque;
        struct EnabledLink(VecDeque<RuntimeReply>);
        impl RuntimeTransport for EnabledLink {
            fn query<'a>(&'a mut self, command: u8, args: &'a [u8], _: Duration)
                -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x8c);
                    assert_eq!(args[0], 5);
                    Ok(self.0.pop_front().expect("unexpected rtc enabled request"))
                })
            }
            fn capabilities(&self) -> &[Capability] { &[] }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity { model: "TinySpec".into(), serial_number: None, firmware_version: None, protocol_version: 1 },
            link: Box::new(EnabledLink(VecDeque::from([
                RuntimeReply { status: 4, data: Vec::new() },
                RuntimeReply { status: 5, data: Vec::new() },
                RuntimeReply { status: 0, data: vec![0] },
                RuntimeReply { status: 0, data: vec![1] },
                RuntimeReply { status: 0, data: vec![0] },
                RuntimeReply { status: 0, data: vec![0] },
                RuntimeReply { status: 0, data: vec![2] },
            ]))),
            capabilities: vec![],
            bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session.management(ManagementRequest::RtcEnabled(None), limit).await.unwrap().is_empty());
        assert!(session.management(ManagementRequest::RtcEnabled(Some(true)), limit).await.is_err());
        session.bitmap[0x8c / 8] |= 1 << (0x8c % 8);
        assert!(session.management(ManagementRequest::RtcEnabled(None), limit).await.unwrap().is_empty());
        assert!(session.management(ManagementRequest::RtcEnabled(None), limit).await.unwrap().is_empty());
        assert_eq!(session.management(ManagementRequest::RtcEnabled(None), limit).await.unwrap(), vec![0]);
        assert_eq!(session.management(ManagementRequest::RtcEnabled(Some(true)), limit).await.unwrap(), vec![1]);
        assert_eq!(session.management(ManagementRequest::RtcEnabled(Some(false)), limit).await.unwrap(), vec![0]);
        assert!(session.management(ManagementRequest::RtcEnabled(Some(true)), limit).await.is_err());
        assert!(session.management(ManagementRequest::RtcEnabled(None), limit).await.is_err());
    }

    #[tokio::test]
    async fn mqtt_sleep_reads_writes_validates_and_falls_back_on_legacy() {
        use std::collections::VecDeque;
        struct SleepLink(VecDeque<(Vec<u8>, RuntimeReply)>);
        impl RuntimeTransport for SleepLink {
            fn query<'a>(&'a mut self, command: u8, args: &'a [u8], _: Duration)
                -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x90);
                    let (expected, reply) = self.0.pop_front().expect("unexpected mqtt sleep request");
                    assert_eq!(args, expected.as_slice());
                    Ok(reply)
                })
            }
            fn capabilities(&self) -> &[Capability] { &[] }
        }
        let mut session = RuntimeSession {
            identity: DeviceIdentity { model: "TinySpec".into(), serial_number: None, firmware_version: None, protocol_version: 1 },
            link: Box::new(SleepLink(VecDeque::from([
                (vec![0x0b], RuntimeReply { status: 4, data: Vec::new() }),
                (vec![0x0b], RuntimeReply { status: 5, data: Vec::new() }),
                (vec![0x0b], RuntimeReply { status: 0, data: vec![1, 0, 60, 0] }),
                (vec![0x0b, 1, 0x2c, 0x01], RuntimeReply { status: 0, data: vec![1, 1, 0x2c, 0x01] }),
                (vec![0x0b, 0, 0x2c, 0x01], RuntimeReply { status: 0, data: vec![1, 0, 0x2c, 0x01] }),
                (vec![0x0b, 1, 60, 0], RuntimeReply { status: 0, data: vec![1, 0, 60, 0] }),
                (vec![0x0b], RuntimeReply { status: 0, data: vec![1, 0, 14, 0] }),
            ]))),
            capabilities: vec![],
            bitmap: vec![0; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session.management(ManagementRequest::MqttSleepStatus, limit).await.unwrap().is_empty());
        assert!(session.management(ManagementRequest::MqttSleepConfigure { enabled: true, interval_s: 300 }, limit).await.is_err());
        session.bitmap[0x90 / 8] |= 1 << (0x90 % 8);
        assert!(session.management(ManagementRequest::MqttSleepStatus, limit).await.unwrap().is_empty());
        assert!(session.management(ManagementRequest::MqttSleepStatus, limit).await.unwrap().is_empty());
        assert_eq!(session.management(ManagementRequest::MqttSleepStatus, limit).await.unwrap(), vec![1, 0, 60, 0]);
        assert_eq!(session.management(ManagementRequest::MqttSleepConfigure { enabled: true, interval_s: 300 }, limit).await.unwrap(), vec![1, 1, 0x2c, 0x01]);
        assert_eq!(session.management(ManagementRequest::MqttSleepConfigure { enabled: false, interval_s: 300 }, limit).await.unwrap(), vec![1, 0, 0x2c, 0x01]);
        assert!(session.management(ManagementRequest::MqttSleepConfigure { enabled: true, interval_s: 14 }, limit).await.is_err());
        assert!(session.management(ManagementRequest::MqttSleepConfigure { enabled: true, interval_s: 3601 }, limit).await.is_err());
        assert!(session.management(ManagementRequest::MqttSleepConfigure { enabled: true, interval_s: 60 }, limit).await.is_err());
        assert!(session.management(ManagementRequest::MqttSleepStatus, limit).await.is_err());
    }

    #[test]
    fn recorder_splits_eight_rows_without_skipping_cursor() {
        let mut raw = vec![0; 19];
        raw[9] = 5;
        raw[10] = 17;
        raw[11] = 1;
        raw[12] = 8;
        raw[14] = 55;
        let mut data = encoded(raw);
        data.extend((0..288).map(|index| index as u8));
        let first = recorder_ipc(&data, Some((4, 2, false))).unwrap();
        let second = recorder_ipc(&data, Some((4, 2, true))).unwrap();
        assert_eq!(&words(&first[..72], 18).unwrap()[9..13], &[4, 2, 0, 4]);
        assert_eq!(&words(&second[..72], 18).unwrap()[9..13], &[5, 17, 1, 4]);
        assert_eq!(&first[72..], &data[76..220]);
        assert_eq!(&second[72..], &data[220..364]);
    }

    #[tokio::test]
    async fn wifi_profiles_falls_back_to_single_network_query_on_status_4() {
        use std::collections::VecDeque;

        struct ScriptedLink {
            replies: VecDeque<RuntimeReply>,
            requests: Vec<(u8, Vec<u8>)>,
        }
        impl RuntimeTransport for ScriptedLink {
            fn query<'a>(
                &'a mut self,
                command: u8,
                argument: &'a [u8],
                _: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    self.requests.push((command, argument.to_vec()));
                    self.replies
                        .pop_front()
                        .ok_or_else(|| invalid("Missing scripted reply"))
                })
            }
            fn capabilities(&self) -> &[Capability] {
                &[]
            }
        }

        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: None,
                protocol_version: 1,
            },
            link: Box::new(ScriptedLink {
                replies: VecDeque::from([
                    RuntimeReply {
                        status: 4,
                        data: Vec::new(),
                    },
                    RuntimeReply {
                        status: 0,
                        data: vec![1],
                    },
                ]),
                requests: Vec::new(),
            }),
            capabilities: Vec::new(),
            bitmap: vec![0xff; 32],
        };
        let reply = session
            .management(ManagementRequest::ReadWifiProfiles, Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(reply, vec![0xfe, 1]);
    }

    #[tokio::test]
    async fn wifi_scan_starts_and_indexes_results_on_the_device() {
        struct ScanLink(u8);
        impl RuntimeTransport for ScanLink {
            fn query<'a>(
                &'a mut self,
                command: u8,
                args: &'a [u8],
                _: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    assert_eq!(command, 0x86);
                    let (status, data) = match self.0 {
                        0 => {
                            assert!(args.is_empty());
                            (0, vec![])
                        }
                        1 => {
                            assert_eq!(args, [0]);
                            (7, vec![])
                        }
                        2 => {
                            assert_eq!(args, [0]);
                            (0, vec![0; 112])
                        }
                        3 => {
                            assert_eq!(args, [15]);
                            (0, vec![0; 111])
                        }
                        _ => panic!("Unexpected extra scan request"),
                    };
                    self.0 += 1;
                    Ok(RuntimeReply { status, data })
                })
            }

            fn capabilities(&self) -> &[Capability] {
                &[]
            }
        }

        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: None,
                protocol_version: 1,
            },
            link: Box::new(ScanLink(0)),
            capabilities: Vec::new(),
            bitmap: vec![0xff; 32],
        };
        let limit = Duration::from_secs(1);
        assert!(session
            .management(ManagementRequest::WifiScan(None), limit)
            .await
            .unwrap()
            .is_empty());
        assert!(session
            .management(ManagementRequest::WifiScan(Some(0)), limit)
            .await
            .unwrap_err()
            .to_string()
            .contains("(7)"));
        assert_eq!(
            session
                .management(ManagementRequest::WifiScan(Some(0)), limit)
                .await
                .unwrap(),
            vec![0; 112]
        );
        assert!(session
            .management(ManagementRequest::WifiScan(Some(15)), limit)
            .await
            .is_err());
        assert!(session
            .management(ManagementRequest::WifiScan(Some(16)), limit)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn wifi_profiles_prefers_http_saved_list_and_delete_when_available() {
        struct HttpPortalLink {
            saved: Vec<Vec<u8>>,
        }
        impl RuntimeTransport for HttpPortalLink {
            fn query<'a>(
                &'a mut self,
                _: u8,
                _: &'a [u8],
                _: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async {
                    Err(invalid(
                        "0x80 should not be called when HTTP portal succeeds",
                    ))
                })
            }
            fn list_saved_wifi_http(
                &mut self,
                _: Duration,
            ) -> DeviceTask<'_, Option<Vec<Vec<u8>>>> {
                let items = self.saved.clone();
                Box::pin(async move { Ok(Some(items)) })
            }
            fn delete_saved_wifi_http<'a>(
                &'a mut self,
                ssid: &'a [u8],
                _: Duration,
            ) -> DeviceTask<'a, Option<Vec<Vec<u8>>>> {
                self.saved.retain(|entry| entry.as_slice() != ssid);
                let items = self.saved.clone();
                Box::pin(async move { Ok(Some(items)) })
            }
            fn capabilities(&self) -> &[Capability] {
                &[]
            }
        }

        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: None,
                protocol_version: 1,
            },
            link: Box::new(HttpPortalLink {
                saved: vec![b"Lab".to_vec(), b"Home".to_vec()],
            }),
            capabilities: Vec::new(),
            bitmap: vec![0xff; 32],
        };
        let listed = session
            .management(ManagementRequest::ReadWifiProfiles, Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(
            listed,
            vec![2, 3, b'L', b'a', b'b', 4, b'H', b'o', b'm', b'e']
        );

        let after_delete = session
            .management(
                ManagementRequest::RemoveWifiProfile(b"Lab".to_vec()),
                Duration::from_secs(1),
            )
            .await
            .unwrap();
        assert_eq!(after_delete, vec![1, 4, b'H', b'o', b'm', b'e']);
    }

    #[tokio::test]
    async fn ha_mqtt_and_connection_commands_follow_firmware_r83_contract() {
        struct HaMockLink {
            log: Vec<(u8, Vec<u8>)>,
            mqtt_broker: Vec<u8>,
            mqtt_ca_saved: bool,
            mqtt_enabled: bool,
            mqtt_compact: bool,
            ha_interval: u16,
            ha_armed: bool,
            ha_live: bool,
        }

        impl HaMockLink {
            fn mqtt_bytes(&self) -> Vec<u8> {
                let mut out = vec![0u8; 72];
                out[0] = 2;
                out[1] = u8::from(self.mqtt_enabled);
                out[2] = 0;
                out[3] = (u8::from(self.mqtt_ca_saved) << 1) | (u8::from(self.mqtt_compact) << 2);
                out[4..6].copy_from_slice(&8883u16.to_le_bytes());
                out[6..8].copy_from_slice(&10u16.to_le_bytes());
                let len = self.mqtt_broker.len().min(63);
                out[8..8 + len].copy_from_slice(&self.mqtt_broker[..len]);
                out
            }

            fn connection_bytes(&self) -> Vec<u8> {
                let mut out = self.mqtt_bytes();
                out.resize(96, 0);
                out[72] = 1;
                out[73] = 7;
                out[74] = 1;
                out[75] = 3;
                out[76] = 3;
                out[77] = u8::from(self.ha_live);
                out[80..84].copy_from_slice(&[192, 168, 1, 50]);
                out[84..88].copy_from_slice(&(-58i32).to_le_bytes());
                out[92..96].copy_from_slice(&12345u32.to_le_bytes());
                out
            }
        }

        impl RuntimeTransport for HaMockLink {
            fn capabilities(&self) -> &[Capability] {
                &[]
            }

            fn query<'a>(
                &'a mut self,
                operation: u8,
                argument: &'a [u8],
                _limit: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    self.log.push((operation, argument.to_vec()));
                    let data = match operation {
                        0x8e => {
                            if argument.len() == 2 {
                                self.ha_interval = u16::from_le_bytes([argument[0], argument[1]]);
                            } else if argument.len() == 1 {
                                self.ha_armed = argument[0] == 1;
                            }
                            let mut out = self.ha_interval.to_le_bytes().to_vec();
                            out.push(u8::from(self.ha_armed));
                            out
                        }
                        0x8f => {
                            if argument.len() == 1 {
                                self.ha_live = argument[0] == 1;
                            }
                            vec![u8::from(self.ha_live)]
                        }
                        0x90 => match argument.first().copied() {
                            None => self.mqtt_bytes(),
                            Some(0x01) => {
                                self.mqtt_broker = argument[1..].to_vec();
                                self.mqtt_bytes()
                            }
                            Some(0x05) => {
                                self.mqtt_enabled = argument.get(1).copied().unwrap_or(0) == 1;
                                self.mqtt_bytes()
                            }
                            Some(0x07) => {
                                self.mqtt_ca_saved = true;
                                self.mqtt_bytes()
                            }
                            Some(0x08) => [0i32, 0, 0, 2]
                                .into_iter()
                                .flat_map(i32::to_le_bytes)
                                .collect(),
                            Some(0x09) => {
                                self.mqtt_compact = argument.get(1).copied().unwrap_or(0) == 1;
                                self.mqtt_bytes()
                            }
                            _ => self.mqtt_bytes(),
                        },
                        0x91 => self.connection_bytes(),
                        0x68 => vec![argument.first().copied().unwrap_or(0)],
                        _ => Vec::new(),
                    };
                    Ok(RuntimeReply { status: 0, data })
                })
            }

            fn close(&mut self) -> DeviceTask<'_, ()> {
                Box::pin(async { Ok(()) })
            }
        }

        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: Some("r83".into()),
                protocol_version: 1,
            },
            link: Box::new(HaMockLink {
                log: Vec::new(),
                mqtt_broker: Vec::new(),
                mqtt_ca_saved: false,
                mqtt_enabled: false,
                mqtt_compact: true,
                ha_interval: 60,
                ha_armed: false,
                ha_live: false,
            }),
            capabilities: Vec::new(),
            bitmap: vec![0xff; 32],
        };
        let limit = Duration::from_secs(1);

        let monitor = session
            .management(ManagementRequest::HaMonitorConfigure(120), limit)
            .await
            .unwrap();
        assert_eq!(monitor, vec![120, 0, 0]);
        let armed = session
            .management(ManagementRequest::HaMonitorSetArmed(true), limit)
            .await
            .unwrap();
        assert_eq!(armed, vec![120, 0, 1]);

        let live = session
            .management(ManagementRequest::HaLiveSet(true), limit)
            .await
            .unwrap();
        assert_eq!(live, vec![1]);

        // Switching to MQTT before broker/CA is configured must fail.
        assert!(session
            .management(
                ManagementRequest::ConnectionSet {
                    link: 2,
                    compact: true,
                },
                limit,
            )
            .await
            .is_err());

        let pem = b"-----BEGIN CERTIFICATE-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\n-----END CERTIFICATE-----\n".to_vec();
        // v2 firmware rejects TCP MQTT configuration.
        assert!(session
            .management(
                ManagementRequest::MqttConfigure {
                    broker: "192.168.1.10".into(),
                    port: 1883,
                    interval_s: 15,
                    username: "ha".into(),
                    password: "secret".into(),
                    ca_pem: Vec::new(),
                    compact: true,
                    tls: false,
                },
                limit,
            )
            .await
            .is_err());

        let mqtt = session
            .management(
                ManagementRequest::MqttConfigure {
                    broker: "192.168.1.10".into(),
                    port: 8883,
                    interval_s: 15,
                    username: "ha".into(),
                    password: "secret".into(),
                    ca_pem: pem,
                    compact: false,
                    tls: true,
                },
                limit,
            )
            .await
            .unwrap();
        assert_eq!(mqtt.len(), 72);
        assert_eq!(mqtt[3] & 2, 2);

        let diag = session
            .management(ManagementRequest::MqttDiagnostics, limit)
            .await
            .unwrap();
        assert_eq!(diag.len(), 16);

        let switched = session
            .management(
                ManagementRequest::ConnectionSet {
                    link: 2,
                    compact: false,
                },
                limit,
            )
            .await
            .unwrap();
        assert_eq!(switched, vec![1, 2, 0, 1]);
    }

    #[tokio::test]
    async fn mqtt_v3_supports_tcp_without_ca_and_v3_status_flags() {
        struct MqttV3MockLink {
            broker: Vec<u8>,
            enabled: bool,
            compact: bool,
            tls: bool,
            ca_saved: bool,
        }

        impl MqttV3MockLink {
            fn mqtt_bytes(&self) -> Vec<u8> {
                let mut out = vec![0u8; 72];
                out[0] = 3;
                out[1] = u8::from(self.enabled);
                out[2] = u8::from(self.enabled);
                out[3] = (u8::from(self.ca_saved) << 1)
                    | (u8::from(self.compact) << 2)
                    | (u8::from(!self.tls) << 3);
                out[4..6].copy_from_slice(&(if self.tls { 8883u16 } else { 1883u16 }).to_le_bytes());
                out[6..8].copy_from_slice(&10u16.to_le_bytes());
                let len = self.broker.len().min(63);
                out[8..8 + len].copy_from_slice(&self.broker[..len]);
                out
            }

            fn connection_bytes(&self) -> Vec<u8> {
                let mut out = self.mqtt_bytes();
                out.resize(96, 0);
                out[72] = 1;
                out[73] = 7;
                out[74] = 1;
                out[75] = 3;
                out[80..84].copy_from_slice(&[192, 168, 1, 51]);
                out
            }
        }

        impl RuntimeTransport for MqttV3MockLink {
            fn capabilities(&self) -> &[Capability] {
                &[]
            }

            fn query<'a>(
                &'a mut self,
                operation: u8,
                argument: &'a [u8],
                _limit: Duration,
            ) -> DeviceTask<'a, RuntimeReply> {
                Box::pin(async move {
                    let data = match operation {
                        0x8f => vec![0],
                        0x90 => match argument.first().copied() {
                            None => self.mqtt_bytes(),
                            Some(0x01) => {
                                self.broker = argument[1..].to_vec();
                                self.mqtt_bytes()
                            }
                            Some(0x05) => {
                                self.enabled = argument.get(1).copied().unwrap_or(0) == 1;
                                self.mqtt_bytes()
                            }
                            Some(0x09) => {
                                self.compact = argument.get(1).copied().unwrap_or(0) == 1;
                                self.mqtt_bytes()
                            }
                            Some(0x0a) => {
                                self.tls = argument.get(1).copied().unwrap_or(1) == 1;
                                self.mqtt_bytes()
                            }
                            _ => self.mqtt_bytes(),
                        },
                        0x91 => self.connection_bytes(),
                        0x68 => vec![argument.first().copied().unwrap_or(0)],
                        _ => Vec::new(),
                    };
                    Ok(RuntimeReply { status: 0, data })
                })
            }

            fn close(&mut self) -> DeviceTask<'_, ()> {
                Box::pin(async { Ok(()) })
            }
        }

        let mut session = RuntimeSession {
            identity: DeviceIdentity {
                model: "TinySpec".into(),
                serial_number: None,
                firmware_version: Some("r93".into()),
                protocol_version: 1,
            },
            link: Box::new(MqttV3MockLink {
                broker: Vec::new(),
                enabled: false,
                compact: true,
                tls: true,
                ca_saved: false,
            }),
            capabilities: Vec::new(),
            bitmap: vec![0xff; 32],
        };
        let limit = Duration::from_secs(1);

        let configured = session
            .management(
                ManagementRequest::MqttConfigure {
                    broker: "192.168.1.20".into(),
                    port: 1883,
                    interval_s: 10,
                    username: "tinyspec".into(),
                    password: "secret".into(),
                    ca_pem: Vec::new(),
                    compact: true,
                    tls: false,
                },
                limit,
            )
            .await
            .unwrap();
        assert_eq!(configured[0], 3);
        assert_eq!(configured[3] & 8, 8);
        assert_eq!(configured[3] & 2, 0);

        // Connection status and ConnectionSet work for TCP without CA.
        let conn = session
            .management(ManagementRequest::ConnectionStatus, limit)
            .await
            .unwrap();
        assert_eq!(conn[0], 3);
        assert_eq!(conn[3] & 8, 8);

        let switched = session
            .management(
                ManagementRequest::ConnectionSet {
                    link: 2,
                    compact: true,
                },
                limit,
            )
            .await
            .unwrap();
        assert_eq!(switched, vec![1, 2, 1, 1]);
    }
}
