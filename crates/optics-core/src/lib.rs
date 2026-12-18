//! Numerical operations on spectra, independent of acquisition and UI.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpectrumError {
    Empty,
    LengthMismatch,
    InvalidWavelengths,
    NonFiniteIntensity,
}

/// Finds the wavelength in nm of the highest sampled intensity.
/// A tie returns the shortest wavelength. No interpolation is performed.
pub fn peak_wavelength_nm(wavelength_nm: &[f64], intensity: &[f64]) -> Result<f64, SpectrumError> {
    if wavelength_nm.len() != intensity.len() {
        return Err(SpectrumError::LengthMismatch);
    }
    if wavelength_nm.is_empty() {
        return Err(SpectrumError::Empty);
    }
    if wavelength_nm.iter().any(|nm| !nm.is_finite() || *nm <= 0.0)
        || wavelength_nm.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(SpectrumError::InvalidWavelengths);
    }

    let mut peak_index = 0;
    for (index, value) in intensity.iter().enumerate() {
        if !value.is_finite() {
            return Err(SpectrumError::NonFiniteIntensity);
        }
        if *value > intensity[peak_index] {
            peak_index = index;
        }
    }
    Ok(wavelength_nm[peak_index])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_peak_and_prefers_shorter_wavelength_on_tie() {
        let wavelengths = [450.0, 550.0, 650.0];
        assert_eq!(
            peak_wavelength_nm(&wavelengths, &[0.0, 1.0, 0.0]),
            Ok(550.0)
        );
        assert_eq!(
            peak_wavelength_nm(&wavelengths, &[1.0, 1.0, 0.0]),
            Ok(450.0)
        );
    }

    #[test]
    fn rejects_invalid_spectra() {
        assert_eq!(peak_wavelength_nm(&[], &[]), Err(SpectrumError::Empty));
        assert_eq!(
            peak_wavelength_nm(&[450.0], &[]),
            Err(SpectrumError::LengthMismatch)
        );
        assert_eq!(
            peak_wavelength_nm(&[550.0, 450.0], &[1.0, 0.0]),
            Err(SpectrumError::InvalidWavelengths)
        );
        assert_eq!(
            peak_wavelength_nm(&[550.0], &[f64::NAN]),
            Err(SpectrumError::NonFiniteIntensity)
        );
    }
}

/// Peak-normalized estimate within the range of the supplied band centers.
/// Divides counts by effective bandwidth, then applies shape-preserving
/// cubic interpolation on a 1 nm grid. No extrapolation is performed.
pub fn estimate_relative_spectrum(bands: &[(u16, f64)], counts: &[f64]) -> Option<Vec<(u16, f64)>> {
    if bands.len() != counts.len() || bands.len() < 2 {
        return None;
    }
    if bands.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        || bands
            .iter()
            .any(|&(_, width)| !width.is_finite() || width <= 0.0)
        || counts
            .iter()
            .any(|&count| !count.is_finite() || !(0.0..65535.0).contains(&count))
        || counts.iter().sum::<f64>() <= 30.0
    {
        return None;
    }
    let values: Vec<_> = bands
        .iter()
        .zip(counts)
        .map(|(&(_, width), count)| count / width)
        .collect();
    let peak = values.iter().copied().fold(0.0, f64::max);
    if !peak.is_finite() || peak == 0.0 {
        return None;
    }
    let lengths: Vec<_> = bands
        .windows(2)
        .map(|pair| f64::from(pair[1].0 - pair[0].0))
        .collect();
    let slopes: Vec<_> = values
        .windows(2)
        .zip(&lengths)
        .map(|(pair, length)| (pair[1] / peak - pair[0] / peak) / length)
        .collect();
    let mut tangents = Vec::with_capacity(bands.len());
    tangents.push(slopes[0]);
    for (pair, spacing) in slopes.windows(2).zip(lengths.windows(2)) {
        let [left, right] = [pair[0], pair[1]];
        let tangent = if left * right <= 0.0 {
            0.0
        } else {
            let w1 = 2.0 * spacing[1] + spacing[0];
            let w2 = spacing[1] + 2.0 * spacing[0];
            (w1 + w2) / (w1 / left + w2 / right)
        };
        tangents.push(tangent);
    }
    tangents.push(*slopes.last()?);

    let mut result = Vec::new();
    for (index, band) in bands.windows(2).enumerate() {
        let (start, end) = (band[0].0, band[1].0);
        let (a, b) = (values[index] / peak, values[index + 1] / peak);
        let length = lengths[index];
        let (m0, m1) = (length * tangents[index], length * tangents[index + 1]);
        for nm in start..end {
            let t = f64::from(nm - start) / length;
            let delta = b - a;
            let intensity =
                a + t * (m0 + t * (3.0 * delta - 2.0 * m0 - m1 + t * (m0 + m1 - 2.0 * delta)));
            result.push((nm, intensity.clamp(a.min(b), a.max(b))));
        }
    }
    result.push((bands.last()?.0, values.last()? / peak));
    Some(result)
}

#[cfg(test)]
mod reconstruction_tests {
    use super::estimate_relative_spectrum;

    #[test]
    fn preserves_band_centers_without_overshoot_on_an_uneven_grid() {
        let bands = [(410, 20.0), (420, 40.0), (490, 20.0), (510, 20.0)];
        let points = estimate_relative_spectrum(&bands, &[100.0, 800.0, 200.0, 200.0]).unwrap();
        assert_eq!(points.len(), 101);
        assert_eq!(points[0], (410, 0.25));
        assert_eq!(points[10], (420, 1.0));
        assert_eq!(points[80], (490, 0.5));
        assert_eq!(points[100], (510, 0.5));
        assert!(points[..=10].windows(2).all(|p| p[0].1 <= p[1].1));
        assert!(points[10..=80].windows(2).all(|p| p[0].1 >= p[1].1));
        assert!(points[80..].iter().all(|p| p.1 == 0.5));
    }

    #[test]
    fn rejects_invalid_clipped_and_low_signal_bands() {
        let bands = [(410, 20.0), (490, 20.0)];
        for counts in [[0.0, 30.0], [40.0, 65535.0], [f64::NAN, 40.0], [-1.0, 40.0]] {
            assert!(estimate_relative_spectrum(&bands, &counts).is_none());
        }
        assert!(estimate_relative_spectrum(&[(490, 20.0), (410, 20.0)], &[40.0, 40.0]).is_none());
    }
}

/// SHSE-UV daylight model from firmware dad802b. The reported UVI is confined
/// to the observed equivalent-count interval. The equivalent count itself is
/// available for any exposure accepted by the instrument's normalization.
pub fn estimate_daylight_uv(
    raw: u32,
    gain_milli: u32,
    integration_us: u32,
) -> Option<(u32, Option<u32>)> {
    if raw > 0xfffff || gain_milli % 1000 != 0 || integration_us % 1000 != 0 {
        return None;
    }
    let gain = gain_milli / 1000;
    let ms = integration_us / 1000;
    if !(1..=18).contains(&gain) || !(1..=400).contains(&ms) {
        return None;
    }
    let exposure = gain * ms;
    if 7200 % exposure != 0 || 7200 / exposure > 288 {
        return None;
    }
    let equivalent = raw * (7200 / exposure);
    let tenths = (6467..=11500).contains(&equivalent).then(|| {
        let scaled = u64::from(equivalent) * 792_957_262;
        ((scaled.saturating_sub(4_531_311_458_461) + 50_000_000_000) / 100_000_000_000) as u32
    });
    Some((equivalent, tenths))
}

#[cfg(test)]
mod daylight_uv_tests {
    use super::estimate_daylight_uv;

    #[test]
    fn matches_daylight_model_within_its_observed_interval() {
        assert_eq!(
            estimate_daylight_uv(7000, 18000, 400000),
            Some((7000, Some(10)))
        );
        assert_eq!(
            estimate_daylight_uv(3500, 9000, 400000),
            Some((7000, Some(10)))
        );
        assert_eq!(estimate_daylight_uv(100, 18000, 400000), Some((100, None)));
        assert_eq!(estimate_daylight_uv(7000, 18100, 400000), None);
    }
}
