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

impl RuntimeSession {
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
                Ok(encoded([
                    u32::from(settings) | (u32::from(recorder) << 1) | (u32::from(power) << 2),
                    if settings { 7 } else { 0 },
                    u32::from(recorder),
                ]))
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
            PrepareRecorder => {
                if !supports(&self.bitmap, 0x82) {
                    return Err(invalid("Recorder unavailable"));
                }
                Ok(Vec::new())
            }
            StartRecorder => self.command(0x82, &[2], limit).await,
            ReadWifiProfiles => {
                let response = self.link.query(0x80, &[0xff], limit).await?;
                if response.status == 0 {
                    return Ok(response.data);
                }
                // Runtime API 1.49 / 1.51 only stores one Wi-Fi credential and rejects [0xff] with status 4.
                // Fall back to empty 0x80 query, tagging the response with 0xfe so callers distinguish single-network mode.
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
                if data.len() != 104 {
                    return Err(invalid("Invalid Runtime Wi-Fi status response"));
                }
                Ok(data)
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
                checked(response)
            }
            RemoveWifiProfile(ssid) => {
                if ssid.is_empty() {
                    return self.command(0x80, &[0], limit).await;
                }
                if ssid.len() > 32 || ssid.contains(&0) {
                    return Err(invalid("Invalid Wi-Fi SSID"));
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
                if kind > 1 {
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
                if data.len() != 1 {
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
    fn settings_map_wire_order_to_existing_ui_fields() {
        let mut input: Vec<u32> = (0..25).collect();
        input[0] = 7;
        let output = words(&settings_ipc(&encoded(input)).unwrap(), 25).unwrap();
        assert_eq!(output[0], 7);
        assert_eq!(&output[1..9], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&output[9..15], &[19, 20, 21, 22, 23, 24]);
        assert_eq!(&output[15..], &[9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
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
}
