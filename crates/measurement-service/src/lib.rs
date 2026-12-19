//! Live measurement orchestration independent of the desktop and BLE runtimes.

use device_core::{
    Capability, DeviceError, DeviceSession, FlickerWaveform, ManagementRequest, MetricReading,
    RuntimeQuery, SpectrumFrame,
};
use std::time::Duration;

pub use optics_core::{
    build_glass_sample, compare_glass_samples, compute_blue_light_screening, estimate_daylight_uv,
    normalize_glass_preview, BlueLightInput, BlueLightScreening, BlueLightState, GlassComparison,
    GlassComparisonError, GlassSample, GlassSampleError, GlassSampleInput, GlassUvInput,
    IrDetector, IrReading, BLUE_DEFAULT_GAIN_PPM, BLUE_DEFAULT_MIN_MILLILUX,
    GLASS_MIN_SIGNAL_COUNTS,
};

#[derive(Default)]
pub struct LiveMeasurement {
    session: Option<Box<dyn DeviceSession>>,
    previous_timestamp: Option<u32>,
}

impl LiveMeasurement {
    pub fn is_connected(&self) -> bool {
        self.session.is_some()
    }

    pub fn start(&mut self, session: Box<dyn DeviceSession>) {
        assert!(
            !self.is_connected(),
            "disconnect before replacing a session"
        );
        self.previous_timestamp = None;
        self.session = Some(session);
    }

    pub async fn poll(&mut self, timeout: Duration) -> Result<Option<SpectrumFrame>, DeviceError> {
        let Some(session) = self.session.as_mut() else {
            return Err(
                std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device").into(),
            );
        };
        match session.acquire_spectrum(timeout).await {
            Ok(Some(frame)) if self.previous_timestamp != Some(frame.timestamp_ms) => {
                self.previous_timestamp = Some(frame.timestamp_ms);
                Ok(Some(frame))
            }
            Ok(_) => Ok(None),
            Err(error) => {
                let _ = self.disconnect().await;
                Err(error)
            }
        }
    }

    pub async fn poll_metric(
        &mut self,
        metric: Capability,
        timeout: Duration,
    ) -> Result<MetricReading, DeviceError> {
        let Some(session) = self.session.as_mut() else {
            return Err(
                std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device").into(),
            );
        };
        if !session.capabilities().contains(&metric) {
            return Ok(MetricReading::Unsupported);
        }
        session.read_metric(metric, timeout).await
    }

    pub async fn flicker_waveform(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<FlickerWaveform>, DeviceError> {
        let Some(session) = self.session.as_mut() else {
            return Err(
                std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device").into(),
            );
        };
        session.read_flicker_waveform(timeout).await
    }

    pub async fn manage(
        &mut self,
        request: ManagementRequest,
        timeout: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        let session = self.session.as_mut().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device")
        })?;
        session.manage(request, timeout).await
    }

    pub async fn query_runtime(
        &mut self,
        query: RuntimeQuery,
        argument: Option<u8>,
        timeout: Duration,
    ) -> Result<Vec<u8>, DeviceError> {
        let session = self.session.as_mut().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device")
        })?;
        session.query_runtime(query, argument, timeout).await
    }

    pub async fn request_sampling_window(
        &mut self,
        mask: u8,
        duration_100ms: u8,
        timeout: Duration,
    ) -> Result<(), DeviceError> {
        let session = self.session.as_mut().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "No active device")
        })?;
        session
            .request_sampling_window(mask, duration_100ms, timeout)
            .await
    }

    pub async fn disconnect(&mut self) -> Result<(), DeviceError> {
        self.previous_timestamp = None;
        if let Some(session) = self.session.take() {
            session.disconnect().await?;
        }
        Ok(())
    }
}

/// Reconstructs the selected bands of a valid raw frame on the host.
pub fn estimate_relative_spectrum(
    frame: &SpectrumFrame,
    bands: &[(u16, f64)],
    saturated_mask: u32,
) -> Option<Vec<(u16, f64)>> {
    if frame.flags & saturated_mask != 0
        || frame.spectrum.unit != device_core::SpectrumUnit::RawCounts
    {
        return None;
    }
    let counts: Option<Vec<_>> = bands
        .iter()
        .map(|&(nm, _)| {
            let index = frame
                .spectrum
                .wavelength_nm
                .iter()
                .position(|&value| value == f64::from(nm))?;
            frame.spectrum.values.get(index).copied()
        })
        .collect();
    optics_core::estimate_relative_spectrum(bands, &counts?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use device_core::{DeviceIdentity, DeviceTask, Spectrum, SpectrumUnit};
    use std::{
        collections::VecDeque,
        io,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    struct StubSession {
        identity: DeviceIdentity,
        timestamps: VecDeque<Option<u32>>,
        disconnects: Arc<AtomicUsize>,
    }

    impl DeviceSession for StubSession {
        fn identity(&self) -> &DeviceIdentity {
            &self.identity
        }

        fn capabilities(&self) -> &[Capability] {
            &[Capability::Spectrum]
        }

        fn acquire_spectrum(&mut self, _: Duration) -> DeviceTask<'_, Option<SpectrumFrame>> {
            Box::pin(async move {
                let timestamp = self
                    .timestamps
                    .pop_front()
                    .ok_or_else(|| io::Error::other("link lost"))?;
                Ok(timestamp.map(|timestamp_ms| SpectrumFrame {
                    timestamp_ms,
                    integration_us: 50040,
                    gain_milli: 1000,
                    flags: 0,
                    spectrum: Spectrum {
                        wavelength_nm: vec![450.],
                        values: vec![5.],
                        unit: SpectrumUnit::RawCounts,
                    },
                }))
            })
        }

        fn disconnect(self: Box<Self>) -> DeviceTask<'static, ()> {
            Box::pin(async move {
                self.disconnects.fetch_add(1, Ordering::Relaxed);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn filters_cached_frames_cleans_up_lost_links_and_resets_on_reconnect() {
        let mut live = LiveMeasurement::default();
        let disconnects = Arc::new(AtomicUsize::new(0));
        let session = |timestamps| {
            Box::new(StubSession {
                identity: DeviceIdentity {
                    model: "TinySpec".into(),
                    serial_number: None,
                    firmware_version: None,
                    protocol_version: 1,
                },
                timestamps,
                disconnects: disconnects.clone(),
            })
        };
        let limit = Duration::from_secs(1);
        live.start(session(
            [Some(u32::MAX), Some(u32::MAX), None, Some(0)].into(),
        ));
        assert_eq!(
            live.poll(limit).await.unwrap().unwrap().timestamp_ms,
            u32::MAX
        );
        assert!(live.poll(limit).await.unwrap().is_none());
        assert!(live.poll(limit).await.unwrap().is_none());
        assert_eq!(live.poll(limit).await.unwrap().unwrap().timestamp_ms, 0);
        assert!(live.poll(limit).await.is_err());
        assert!(!live.is_connected());

        live.start(session([Some(0)].into()));
        assert_eq!(live.poll(limit).await.unwrap().unwrap().timestamp_ms, 0);
        live.disconnect().await.unwrap();
        live.disconnect().await.unwrap();
        assert!(!live.is_connected());
        assert_eq!(disconnects.load(Ordering::Relaxed), 2);
    }
}
