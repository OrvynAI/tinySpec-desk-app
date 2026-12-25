//! Numerical operations on spectra, independent of acquisition and UI.

pub mod reconstruct;
pub use reconstruct::{
    reconstruct_c09_from_ordered_12, reconstruct_c09_spectrum, try_reconstruct_c09_from_ordered_12,
    try_reconstruct_c09_spectrum, ReconstructError, ReconstructedSpectrum, C09_MODEL_ID,
    PRODUCT_V2_CALIBRATION_ID, PRODUCT_V2_SLOTS, TCS_CALIBRATION_ONE,
};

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

/// SHSE-UV daylight model from firmware e064df8. Outside the observed
/// equivalent-count interval (6467..=11500), UVI is an unvalidated extrapolation.
pub fn estimate_daylight_uv(
    raw: u32,
    gain_milli: u32,
    integration_us: u32,
) -> Option<(Option<u32>, u32)> {
    if raw > 0xfffff || gain_milli % 1000 != 0 || integration_us % 1000 != 0 {
        return None;
    }
    let gain = gain_milli / 1000;
    let ms = integration_us / 1000;
    if !(1..=18).contains(&gain) || !(1..=400).contains(&ms) {
        return None;
    }
    let exposure = gain * ms;
    if 7200 % exposure != 0 {
        return None;
    }
    let ratio = 7200 / exposure;
    let equivalent = u64::from(raw) * u64::from(ratio);
    let scaled = equivalent * 792_957_262;
    let tenths = ((scaled.saturating_sub(4_531_311_458_461) + 50_000_000_000)
        / 100_000_000_000) as u32;
    Some(((ratio <= 288).then(|| equivalent as u32), tenths))
}

#[cfg(test)]
mod daylight_uv_tests {
    use super::estimate_daylight_uv;

    #[test]
    fn matches_daylight_model_within_its_observed_interval() {
        assert_eq!(
            estimate_daylight_uv(7000, 18000, 400000),
            Some((Some(7000), 10))
        );
        assert_eq!(
            estimate_daylight_uv(3500, 9000, 400000),
            Some((Some(7000), 10))
        );
        assert_eq!(
            estimate_daylight_uv(100, 18000, 400000),
            Some((Some(100), 0))
        );
        assert_eq!(
            estimate_daylight_uv(12000, 18000, 400000),
            Some((Some(12000), 50))
        );
        assert_eq!(estimate_daylight_uv(7000, 18100, 400000), None);
    }
}

/// Expected Runtime C09 spectrum model ID for 380–780 nm blue-light screening.
pub const BLUE_SCREEN_MODEL_ID: u32 = 2_026_120_109;
pub const BLUE_DEFAULT_GAIN_PPM: u32 = 1_000_000;
pub const BLUE_DEFAULT_MIN_MILLILUX: u32 = 1_000;

/// CIE 1931 photopic luminosity function V(lambda), U16, 380..=780 nm / 1 nm.
/// Source: firmware `apps/hello/include/glass_photopic.h` (commit e77e32f).
const CIE_Y_PHOTOPIC_U16: [u16; 401] = [
    0, 0, 0, 3, 7, 7, 7, 7, 7, 7, 7, 7, 7, 10, 13, 13, 13, 16, 20, 23, 26, 29, 33, 36, 39, 43, 46,
    56, 66, 72, 79, 92, 105, 118, 131, 151, 170, 193, 216, 239, 262, 305, 347, 390, 433, 485, 537,
    593, 649, 705, 760, 829, 898, 967, 1035, 1108, 1180, 1262, 1343, 1425, 1507, 1596, 1684, 1773,
    1861, 1959, 2058, 2166, 2274, 2382, 2490, 2621, 2752, 2884, 3015, 3159, 3303, 3460, 3618, 3775,
    3932, 4116, 4299, 4479, 4660, 4863, 5066, 5292, 5518, 5741, 5964, 6245, 6527, 6812, 7097, 7412,
    7727, 8071, 8415, 8762, 9109, 9506, 9902, 10299, 10695, 11148, 11600, 12108, 12615, 13123,
    13631, 14293, 14955, 15620, 16285, 17039, 17793, 18635, 19477, 20322, 21168, 22272, 23376,
    24481, 25585, 26764, 27944, 29199, 30454, 31709, 32964, 34344, 35723, 37103, 38482, 39839,
    41195, 42529, 43863, 45196, 46530, 47621, 48712, 49803, 50894, 51891, 52887, 53788, 54689,
    55590, 56491, 57186, 57881, 58572, 59263, 59866, 60469, 60984, 61498, 62009, 62520, 62864,
    63209, 63553, 63897, 64165, 64434, 64627, 64821, 65014, 65207, 65273, 65338, 65404, 65469,
    65469, 65469, 65404, 65338, 65273, 65207, 64991, 64775, 64562, 64349, 64067, 63785, 63435,
    63084, 62737, 62389, 61911, 61433, 60951, 60469, 59932, 59394, 58801, 58208, 57612, 57015,
    56311, 55606, 54902, 54197, 53457, 52716, 51940, 51163, 50387, 49610, 48797, 47985, 47169,
    46353, 45527, 44701, 43866, 43030, 42191, 41353, 40510, 39668, 38826, 37984, 37145, 36306,
    35471, 34635, 33800, 32964, 32155, 31345, 30536, 29727, 28927, 28128, 27338, 26548, 25759,
    24969, 24182, 23396, 22610, 21823, 21063, 20303, 19569, 18835, 18101, 17367, 16738, 16109,
    15479, 14850, 14260, 13671, 13120, 12570, 12019, 11469, 10987, 10505, 10024, 9542, 9096, 8651,
    8241, 7831, 7422, 7012, 6678, 6344, 6013, 5682, 5380, 5079, 4807, 4535, 4266, 3998, 3781, 3565,
    3352, 3139, 2949, 2759, 2592, 2425, 2261, 2097, 1982, 1868, 1753, 1638, 1540, 1442, 1360, 1278,
    1196, 1114, 1049, 983, 914, 845, 790, 734, 685, 636, 587, 537, 505, 472, 439, 406, 380, 354,
    331, 308, 288, 269, 252, 236, 220, 203, 190, 177, 167, 157, 147, 138, 131, 125, 115, 105, 98,
    92, 85, 79, 72, 66, 62, 59, 56, 52, 49, 46, 43, 39, 36, 33, 33, 33, 29, 26, 26, 26, 23, 20, 16,
    13, 13, 13, 13, 13, 13, 13, 10, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 3, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// IEC 62471:2006 Table 4.2 blue-light hazard weighting B(lambda) in ppm.
/// Strictly covers 380..=700 nm; never extrapolates 300..379 nm.
pub fn blue_weight_ppm(nm: u16) -> u32 {
    const KNOTS: [u32; 25] = [
        10_000, 13_000, 25_000, 50_000, 100_000, 200_000, 400_000, 800_000, 900_000, 950_000,
        980_000, 1_000_000, 1_000_000, 970_000, 940_000, 900_000, 800_000, 700_000, 620_000,
        550_000, 450_000, 400_000, 220_000, 160_000, 100_000,
    ];
    const TAIL: [u32; 100] = [
        100_000, 95_499, 91_201, 87_096, 83_176, 79_433, 75_858, 72_444, 69_183, 66_069, 63_096,
        60_256, 57_544, 54_954, 52_481, 50_119, 47_863, 45_709, 43_652, 41_687, 39_811, 38_019,
        36_308, 34_674, 33_113, 31_623, 30_200, 28_840, 27_542, 26_303, 25_119, 23_988, 22_909,
        21_878, 20_893, 19_953, 19_055, 18_197, 17_378, 16_596, 15_849, 15_136, 14_454, 13_804,
        13_183, 12_589, 12_023, 11_482, 10_965, 10_471, 10_000, 9_550, 9_120, 8_710, 8_318, 7_943,
        7_586, 7_244, 6_918, 6_607, 6_310, 6_026, 5_754, 5_495, 5_248, 5_012, 4_786, 4_571, 4_365,
        4_169, 3_981, 3_802, 3_631, 3_467, 3_311, 3_162, 3_020, 2_884, 2_754, 2_630, 2_512, 2_399,
        2_291, 2_188, 2_089, 1_995, 1_905, 1_820, 1_738, 1_660, 1_585, 1_514, 1_445, 1_380, 1_318,
        1_259, 1_202, 1_148, 1_096, 1_047,
    ];
    if !(380..=700).contains(&nm) {
        return 0;
    }
    if nm >= 600 {
        return 1_000;
    }
    if nm >= 500 {
        return TAIL[usize::from(nm - 500)];
    }
    let idx = usize::from((nm - 380) / 5);
    let rem = u32::from(nm % 5);
    (KNOTS[idx] * (5 - rem) + KNOTS[idx + 1] * rem) / 5
}

/// Computes K_B,v in units of 1e-8 W/lm from a 401-point (380..=780 nm, 1 nm) relative SPD.
pub fn blue_light_efficiency_e8(values: &[u16; 401]) -> Option<u32> {
    let mut weighted: u64 = 0;
    let mut photopic: u64 = 0;
    for (i, &raw) in values.iter().enumerate() {
        let v = u64::from(raw);
        let photopic_edge = if i == 0 || i == 400 { 1 } else { 2 };
        photopic += v * u64::from(CIE_Y_PHOTOPIC_U16[i]) * photopic_edge;
        if i <= 320 {
            let blue_edge = if i == 0 || i == 320 { 1 } else { 2 };
            weighted += v * u64::from(blue_weight_ppm(380 + i as u16)) * blue_edge;
        }
    }
    if photopic == 0 {
        return None;
    }
    let den = photopic * 683;
    let num = weighted * 65_535;
    let whole = num / den;
    let k = whole * 100 + ((num - whole * den) * 100 + den / 2) / den;
    u32::try_from(k).ok().filter(|&v| v < u32::MAX)
}

/// Computes the 400..=500 nm spectral energy ratio in permille (0..=1000).
pub fn spectrum_blue_share_permille(values: &[u16; 401]) -> Option<u32> {
    let mut total: u64 = 0;
    let mut blue: u64 = 0;
    for (i, &raw) in values.iter().enumerate() {
        let v = u64::from(raw);
        total += v;
        if (20..=120).contains(&i) {
            blue += v;
        }
    }
    if total == 0 {
        return None;
    }
    Some(((blue * 1_000 + total / 2) / total) as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueLightState {
    Ok,
    Low,
    Saturated,
    Coverage,
    Invalid,
    Range,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlueLightInput<'a> {
    pub spectrum_values: &'a [u16; 401],
    pub spectrum_valid: bool,
    pub spectrum_flags: u32,
    pub spectrum_status: u32,
    pub spectrum_model_id: u32,
    pub spectrum_calibration_id: u32,
    pub spectrum_timestamp_ms: u32,
    pub color_timestamp_ms: u32,
    pub color_flags: u32,
    pub color_calibration_id: u32,
    pub tcs_millilux: Option<u32>,
    pub gain_ppm: u32,
    pub min_millilux: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlueLightScreening {
    pub state: BlueLightState,
    /// Screening band L1..L5 (1..=5), determined from unrounded K*Ev product.
    pub band: Option<u8>,
    /// Normalized 0..=1 position across the 5 equal-width screening bands.
    pub slider_position: Option<f64>,
    /// H = Ev / Ethr * 100% (small-source 100 s reference 1 W/m^2).
    pub h_percent: Option<f64>,
    /// Coherent poly2 illuminance Ev (lx).
    pub lux: Option<f64>,
    /// Reference threshold illuminance Ethr = 1 / K_B,v (lx).
    pub e_thr_lux: Option<f64>,
    /// Blue-light hazard efficacy of luminous radiation K_B,v (W/lm).
    pub k_bv_w_per_lm: Option<f64>,
    /// Blue-light weighted irradiance E_B = K_B,v * Ev (W/m^2).
    pub e_b_w_per_m2: Option<f64>,
    /// 400–500 nm spectral energy ratio (%).
    pub blue_share_percent: Option<f64>,
    /// Raw fixed-point fields matching firmware `blue_light_display.h`.
    pub k_e8: Option<u32>,
    pub e_b_micro: Option<u32>,
    pub e_thr_tenths: Option<u32>,
    pub h_hundredths: Option<u32>,
}

impl BlueLightScreening {
    fn empty(state: BlueLightState, lux: Option<f64>) -> Self {
        Self {
            state,
            band: None,
            slider_position: None,
            h_percent: None,
            lux,
            e_thr_lux: None,
            k_bv_w_per_lm: None,
            e_b_w_per_m2: None,
            blue_share_percent: None,
            k_e8: None,
            e_b_micro: None,
            e_thr_tenths: None,
            h_hundredths: None,
        }
    }
}

/// Computes blue-light auxiliary screening metrics matching firmware `blue_light_display.h`.
/// Reference: IEC TR 62778:2014 & IEC 62471:2006 Table 4.2 (380–700 nm estimate).
pub fn compute_blue_light_screening(input: &BlueLightInput<'_>) -> BlueLightScreening {
    const SATURATED: u32 = 1;
    const COLOR_LOW: u32 = 1;
    const COLOR_CLIPPED: u32 = 2;

    if (input.spectrum_flags & SATURATED) != 0 || input.spectrum_status == COLOR_CLIPPED {
        return BlueLightScreening::empty(BlueLightState::Saturated, None);
    }
    if input.spectrum_model_id != BLUE_SCREEN_MODEL_ID {
        return BlueLightScreening::empty(BlueLightState::Coverage, None);
    }
    if input.spectrum_status == COLOR_LOW {
        return BlueLightScreening::empty(BlueLightState::Low, None);
    }
    if !input.spectrum_valid
        || input.spectrum_calibration_id == 0
        || input.color_timestamp_ms != input.spectrum_timestamp_ms
        || input.color_calibration_id != input.spectrum_calibration_id
    {
        return BlueLightScreening::empty(BlueLightState::Invalid, None);
    }
    if (input.color_flags & SATURATED) != 0 {
        return BlueLightScreening::empty(BlueLightState::Saturated, None);
    }
    let Some(millilux) = input.tcs_millilux.filter(|&v| v != u32::MAX) else {
        return BlueLightScreening::empty(BlueLightState::Invalid, None);
    };
    let lux = f64::from(millilux) / 1_000.0;
    if millilux == 0 || millilux < input.min_millilux {
        return BlueLightScreening::empty(BlueLightState::Low, Some(lux));
    }
    let Some(raw_k) = blue_light_efficiency_e8(input.spectrum_values) else {
        return BlueLightScreening::empty(BlueLightState::Invalid, Some(lux));
    };
    if input.gain_ppm == 0 {
        return BlueLightScreening::empty(BlueLightState::Invalid, Some(lux));
    }
    let k = (u64::from(raw_k) * u64::from(input.gain_ppm) + 500_000) / 1_000_000;
    if k == 0 || k >= u64::from(u32::MAX) {
        return BlueLightScreening::empty(BlueLightState::Range, Some(lux));
    }
    let product = k * u64::from(millilux);
    let eb = (product + 50_000) / 100_000;
    let eth = (1_000_000_000 + k / 2) / k;
    if eth == 0 || eb == 0 || eb >= u64::from(u32::MAX) || eth >= u64::from(u32::MAX) {
        return BlueLightScreening::empty(BlueLightState::Range, Some(lux));
    }
    let h_hundredths = ((product + 5_000_000) / 10_000_000) as u32;
    let share = spectrum_blue_share_permille(input.spectrum_values);

    const LIMITS: [u64; 5] = [
        0,
        10_000_000_000,
        30_000_000_000,
        60_000_000_000,
        100_000_000_000,
    ];
    let mut band: usize = 0;
    while band < 4 && product >= LIMITS[band + 1] {
        band += 1;
    }
    let span = if band == 4 {
        product
    } else {
        LIMITS[band + 1] - LIMITS[band]
    };
    let within = if span == 0 {
        0.0
    } else {
        ((product - LIMITS[band]) as f64 / span as f64).clamp(0.0, 1.0)
    };
    let slider_position = ((band as f64 + within) / 5.0).clamp(0.0, 1.0);

    BlueLightScreening {
        state: BlueLightState::Ok,
        band: Some((band + 1) as u8),
        slider_position: Some(slider_position),
        h_percent: Some(f64::from(h_hundredths) / 100.0),
        lux: Some(lux),
        e_thr_lux: Some(eth as f64 / 10.0),
        k_bv_w_per_lm: Some(k as f64 / 1e8),
        e_b_w_per_m2: Some(eb as f64 / 1e6),
        blue_share_percent: share.map(|v| f64::from(v) / 10.0),
        k_e8: Some(k as u32),
        e_b_micro: Some(eb as u32),
        e_thr_tenths: Some(eth as u32),
        h_hundredths: Some(h_hundredths),
    }
}

/// Host-side IR pulse/signal detector matching firmware `runtime/main/ir_detection.h`,
/// extended with exposure-ratio baseline scaling so automatic exposure changes in
/// shared spectral mode (`0x5E:1`) preserve ambient baselines instead of resetting.
#[derive(Debug, Clone)]
pub struct IrDetector {
    nir_base: f64,
    vis_base: f64,
    noise_base: f64,
    last_exposure: Option<f64>,
    samples: u32,
    pulse: u32,
    hold: u32,
    peak: u32,
    history: Vec<u32>,
    capacity: usize,
    settle_samples: u32,
    hold_frames: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrReading {
    pub ready: bool,
    pub detected: bool,
    pub clipped: bool,
    pub strength: u32,
    pub background: u32,
    pub peak: u32,
    pub history: Vec<u32>,
}

impl IrDetector {
    pub fn new(capacity: usize, settle_samples: u32, hold_frames: u32) -> Self {
        Self {
            nir_base: 0.0,
            vis_base: 0.0,
            noise_base: 0.0,
            last_exposure: None,
            samples: 0,
            pulse: 0,
            hold: 0,
            peak: 0,
            history: Vec::with_capacity(capacity),
            capacity: capacity.max(1),
            settle_samples: settle_samples.max(1),
            hold_frames,
        }
    }

    pub fn reset(&mut self) {
        self.nir_base = 0.0;
        self.vis_base = 0.0;
        self.noise_base = 0.0;
        self.last_exposure = None;
        self.samples = 0;
        self.pulse = 0;
        self.hold = 0;
        self.peak = 0;
        self.history.clear();
    }

    pub fn reset_peak(&mut self) {
        self.peak = 0;
    }

    pub fn update(&mut self, nir: u32, vis: u32, clipped: bool) -> IrReading {
        self.update_internal(nir, vis, None, clipped)
    }

    pub fn update_with_exposure(
        &mut self,
        nir: u32,
        vis: u32,
        integration_us: u32,
        gain_milli: u32,
        clipped: bool,
    ) -> IrReading {
        let exposure = (integration_us > 0 && gain_milli > 0)
            .then(|| f64::from(integration_us) * f64::from(gain_milli));
        self.update_internal(nir, vis, exposure, clipped)
    }

    fn rescale_baseline(&mut self, exposure: Option<f64>) {
        let Some(exp) = exposure else {
            return;
        };
        if self.samples > 0 {
            if let Some(prev) = self.last_exposure {
                if prev > 0.0 && (exp - prev).abs() > f64::EPSILON {
                    let ratio = exp / prev;
                    self.nir_base = (self.nir_base * ratio).clamp(0.0, 1e9);
                    self.vis_base = (self.vis_base * ratio).clamp(0.0, 1e9);
                    self.noise_base = (self.noise_base * ratio).clamp(0.0, 1e6);
                }
            }
        }
        self.last_exposure = Some(exp);
    }

    fn update_internal(
        &mut self,
        nir: u32,
        vis: u32,
        exposure: Option<f64>,
        clipped: bool,
    ) -> IrReading {
        if clipped {
            let ready = self.samples >= self.settle_samples;
            if !ready {
                self.reset();
                return IrReading {
                    ready: false,
                    detected: false,
                    clipped: true,
                    strength: 0,
                    background: 0,
                    peak: 0,
                    history: Vec::new(),
                };
            }
            // Keep the settled ambient baseline across transient saturation so the
            // very next auto-exposure frame immediately detects a strong IR source.
            self.rescale_baseline(exposure);
            return IrReading {
                ready: true,
                detected: self.hold > 0,
                clipped: true,
                strength: 0,
                background: self.nir_base.max(0.0).round() as u32,
                peak: self.peak,
                history: self.history.clone(),
            };
        }
        self.rescale_baseline(exposure);
        let nir_f = f64::from(nir);
        let vis_f = f64::from(vis);
        if self.samples == 0 {
            self.nir_base = nir_f;
            self.vis_base = vis_f;
            self.noise_base = 0.0;
        }
        let dn = nir_f - self.nir_base;
        let dv = vis_f - self.vis_base;
        let strength = (dn - if dv > 0.0 { dv * 0.5 } else { 0.0 }).max(0.0);
        let threshold = 8.0 + 4.0 * self.noise_base + self.nir_base / 32.0;
        let ready = self.samples >= self.settle_samples;
        let pulse = ready && strength > if self.pulse > 0 { threshold * 0.5 } else { threshold };
        let strength_u32 = strength.round().clamp(0.0, u32::MAX as f64) as u32;
        if pulse && self.pulse < 250 {
            self.pulse += 1;
            self.hold = self.hold_frames;
            if strength_u32 > self.peak {
                self.peak = strength_u32;
            }
        } else {
            if !pulse {
                self.pulse = 0;
            }
            if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.peak = 0;
            }
            let divisor = if ready { 32.0 } else { 4.0 };
            self.nir_base += (nir_f - self.nir_base) / divisor;
            self.vis_base += (vis_f - self.vis_base) / divisor;
            let noise = dn.abs().min(16.0);
            self.noise_base += (noise - self.noise_base) / 32.0;
        }
        if self.samples < self.settle_samples {
            self.samples += 1;
        }
        let reported_strength = if ready { strength_u32 } else { 0 };
        if self.history.len() == self.capacity {
            self.history.remove(0);
        }
        self.history.push(reported_strength);
        IrReading {
            ready,
            detected: self.hold > 0,
            clipped: false,
            strength: reported_strength,
            background: self.nir_base.max(0.0).round() as u32,
            peak: self.peak,
            history: self.history.clone(),
        }
    }
}

#[cfg(test)]
mod blue_light_and_ir_tests {
    use super::*;

    #[test]
    fn blue_weight_matches_iec_62471_table_and_bounds() {
        assert_eq!(blue_weight_ppm(379), 0);
        assert_eq!(blue_weight_ppm(380), 10_000);
        assert_eq!(blue_weight_ppm(385), 13_000);
        assert_eq!(blue_weight_ppm(437), 1_000_000);
        assert_eq!(blue_weight_ppm(490), 220_000);
        assert_eq!(blue_weight_ppm(495), 160_000);
        assert_eq!(blue_weight_ppm(500), 100_000);
        assert_eq!(blue_weight_ppm(700), 1_000);
        assert_eq!(blue_weight_ppm(701), 0);
    }

    #[test]
    fn blue_screening_matches_firmware_fixed_point_tests() {
        let equal_energy = [65_535u16; 401];
        let k = blue_light_efficiency_e8(&equal_energy).unwrap();
        assert_eq!(spectrum_blue_share_permille(&equal_energy), Some(252));

        let input = BlueLightInput {
            spectrum_values: &equal_energy,
            spectrum_valid: true,
            spectrum_flags: 0,
            spectrum_status: 0,
            spectrum_model_id: BLUE_SCREEN_MODEL_ID,
            spectrum_calibration_id: 7,
            spectrum_timestamp_ms: 190,
            color_timestamp_ms: 190,
            color_flags: 0,
            color_calibration_id: 7,
            tcs_millilux: Some(1_000_000),
            gain_ppm: BLUE_DEFAULT_GAIN_PPM,
            min_millilux: BLUE_DEFAULT_MIN_MILLILUX,
        };
        let result = compute_blue_light_screening(&input);
        assert_eq!(result.state, BlueLightState::Ok);
        assert_eq!(result.k_e8, Some(k));
        assert_eq!(result.e_b_micro, Some(k * 10));
        assert_eq!(result.e_thr_tenths, Some(((1_000_000_000u64 + u64::from(k) / 2) / u64::from(k)) as u32));
        assert_eq!(result.blue_share_percent, Some(25.2));

        let mut low = input.clone();
        low.tcs_millilux = Some(999);
        assert_eq!(compute_blue_light_screening(&low).state, BlueLightState::Low);

        let mut mismatched = input.clone();
        mismatched.color_timestamp_ms = 189;
        assert_eq!(
            compute_blue_light_screening(&mismatched).state,
            BlueLightState::Invalid
        );

        let mut wrong_model = input.clone();
        wrong_model.spectrum_model_id = BLUE_SCREEN_MODEL_ID + 1;
        assert_eq!(
            compute_blue_light_screening(&wrong_model).state,
            BlueLightState::Coverage
        );

        let mut sat = input;
        sat.color_flags = 1;
        assert_eq!(
            compute_blue_light_screening(&sat).state,
            BlueLightState::Saturated
        );
    }

    #[test]
    fn ir_detector_subtracts_background_and_visible_leakage() {
        let mut detector = IrDetector::new(64, 4, 5);
        for _ in 0..4 {
            let r = detector.update(100, 100, false);
            assert!(!r.ready);
        }
        // Visible-only jump should not trigger strong IR detection (dn=20, dv=60 => 20 - 30 <= 0)
        let vis_only = detector.update(120, 160, false);
        assert!(vis_only.ready);
        assert_eq!(vis_only.strength, 0);
        assert!(!vis_only.detected);

        // True NIR spike with flat VIS should trigger detection and update peak
        let ir_pulse = detector.update(250, 100, false);
        assert!(ir_pulse.detected);
        assert!(ir_pulse.strength >= 140);
        assert_eq!(ir_pulse.peak, ir_pulse.strength);
    }

    #[test]
    fn ir_detector_preserves_baseline_across_ae_drop_and_transient_clipping() {
        let mut detector = IrDetector::new(64, 3, 5);
        for _ in 0..3 {
            let r = detector.update_with_exposure(120, 500, 50_040, 64_000, false);
            assert!(!r.ready);
        }
        let calm = detector.update_with_exposure(120, 500, 50_040, 64_000, false);
        assert!(calm.ready);
        assert!(!calm.detected);

        // First frame with bright IR clips before auto-exposure drops gain.
        let clipped = detector.update_with_exposure(18_000, 500, 50_040, 64_000, true);
        assert!(clipped.clipped);
        assert!(clipped.ready);

        // Next frame: AE drops gain 16x (64x -> 4x), NIR jumps while VIS stays ambient.
        let ae_dropped = detector.update_with_exposure(1_200, 32, 50_040, 4_000, false);
        assert!(!ae_dropped.clipped);
        assert!(ae_dropped.detected);
        assert!(ae_dropped.strength >= 1_180);
        assert_eq!(ae_dropped.peak, ae_dropped.strength);

        // Removing IR restores gain to 64x; baseline scales back cleanly to ambient.
        let recovered = detector.update_with_exposure(120, 500, 50_040, 64_000, false);
        assert_eq!(recovered.strength, 0);
        assert!((110..=130).contains(&recovered.background));

        // Pure visible brightness increase with AE drop should not false-trigger IR.
        let mut vis_detector = IrDetector::new(64, 3, 5);
        for _ in 0..4 {
            vis_detector.update_with_exposure(200, 1_000, 50_040, 64_000, false);
        }
        let bright_vis = vis_detector.update_with_exposure(250, 2_500, 50_040, 16_000, false);
        assert!(!bright_vis.detected);
        assert_eq!(bright_vis.strength, 0);
    }
}

/// Minimum raw UV / NIR count required before reporting IRR855 or UVR.
/// Matches firmware `apps/hello/include/glass_display.h` (commit e77e32f).
pub const GLASS_MIN_SIGNAL_COUNTS: u32 = 20;

/// Minimum 400–500 nm reference blue integral required before reporting BLR.
pub const GLASS_MIN_BLUE_INTEGRAL: u64 = 100;

/// Maximum Q16 amplitude scale ratio used when co-scaling live vs. reference SPD.
pub const GLASS_MAX_SCALE_Q16: u32 = 6_553_600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlassUvInput {
    pub counts: u32,
    pub integration_us: u32,
    pub gain_milli: u32,
    pub flags: u32,
    pub timestamp_ms: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct GlassSampleInput<'a> {
    pub spectrum_values: &'a [u16; 401],
    pub spectrum_valid: bool,
    pub spectrum_flags: u32,
    pub spectrum_timestamp_ms: u32,
    pub spectrum_model_id: u32,
    pub color_timestamp_ms: u32,
    pub color_flags: u32,
    pub color_x_micro: u32,
    pub color_y_micro: u32,
    pub tcs_millilux: Option<u32>,
    pub color_calibration_id: u32,
    pub raw_timestamp_ms: u32,
    pub raw_flags: u32,
    pub raw_integration_us: u32,
    pub raw_gain_milli: u32,
    pub raw_nir_counts: u32,
    pub uv: Option<GlassUvInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassSampleError {
    Saturated,
    TimestampMismatch,
    Invalid,
}

/// Validated glass measurement snapshot (reference or live sample).
/// Algorithms and thresholds match firmware `apps/hello/include/glass_display.h` (commit e77e32f).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlassSample {
    pub spectrum_values: [u16; 401],
    pub photopic: u64,
    pub blue: u64,
    pub nir_normalized: u64,
    pub uv_normalized: u64,
    pub uv_valid: bool,
    pub raw_nir_counts: u32,
    pub raw_uv_counts: Option<u32>,
    pub u_prime_micro: i32,
    pub v_prime_micro: i32,
    pub millilux: u32,
    pub timestamp_ms: u32,
    pub uv_timestamp_ms: Option<u32>,
    pub model_id: u32,
    pub calibration_id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassComparisonError {
    ModelChanged,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlassComparison {
    /// Q16 amplitude ratio: (live.lux / ref.lux) * (ref.photopic / live.photopic), bounded for plotting.
    pub scale_q16: u32,
    /// Visible light transmittance (%) = live.lux / ref.lux * 100.
    pub vlt_percent: f64,
    /// 855 nm NIR rejection (%) = (1 - live.nir / ref.nir) * 100 when both >= 20 raw counts.
    pub irr855_percent: Option<f64>,
    /// UV rejection (%) = (1 - live.uv / ref.uv) * 100 when both UV frames valid and >= 20 raw counts.
    pub uvr_percent: Option<f64>,
    /// 400–500 nm blue-band rejection (%) scaled by illuminance & CIE Y integral.
    pub blr_percent: Option<f64>,
    /// Euclidean distance in CIE 1976 u'v' chromaticity space.
    pub delta_uv: f64,
    /// Reference spectrum (380..=780 nm, 1 nm) scaled onto the shared relative intensity axis.
    pub reference_points: Vec<(u16, f64)>,
    /// Live glass spectrum (380..=780 nm, 1 nm) co-scaled onto the same relative intensity axis.
    pub live_points: Vec<(u16, f64)>,
}

/// Validates and constructs a coherent glass measurement sample from same-exposure
/// spectrum/color/raw frames plus optional independent UV sensor reading.
pub fn build_glass_sample(input: &GlassSampleInput<'_>) -> Result<GlassSample, GlassSampleError> {
    const SATURATED: u32 = 1;

    if ((input.spectrum_flags | input.color_flags | input.raw_flags) & SATURATED) != 0 {
        return Err(GlassSampleError::Saturated);
    }
    if !input.spectrum_valid {
        return Err(GlassSampleError::Invalid);
    }
    if input.color_timestamp_ms != input.spectrum_timestamp_ms
        || input.raw_timestamp_ms != input.spectrum_timestamp_ms
    {
        return Err(GlassSampleError::TimestampMismatch);
    }
    let Some(millilux) = input
        .tcs_millilux
        .filter(|&v| v != 0 && v != u32::MAX)
    else {
        return Err(GlassSampleError::Invalid);
    };
    if input.color_calibration_id == 0
        || input.raw_integration_us == 0
        || input.raw_gain_milli == 0
    {
        return Err(GlassSampleError::Invalid);
    }

    let x = i64::from(input.color_x_micro);
    let y = i64::from(input.color_y_micro);
    let den = -2 * x + 12 * y + 3_000_000;
    if x <= 0 || y <= 0 || x + y >= 1_000_000 || den <= 0 {
        return Err(GlassSampleError::Invalid);
    }
    let u_prime_micro = ((4_000_000u64 * x as u64) / den as u64) as i32;
    let v_prime_micro = ((9_000_000u64 * y as u64) / den as u64) as i32;

    let mut photopic: u64 = 0;
    let mut blue: u64 = 0;
    for (i, &raw) in input.spectrum_values.iter().enumerate() {
        let v = u64::from(raw);
        let photopic_edge = if i == 0 || i == 400 { 1 } else { 2 };
        photopic += v * u64::from(CIE_Y_PHOTOPIC_U16[i]) * photopic_edge;
        if (20..=120).contains(&i) {
            let blue_edge = if i == 20 || i == 120 { 1 } else { 2 };
            blue += v * blue_edge;
        }
    }
    if photopic == 0 {
        return Err(GlassSampleError::Invalid);
    }

    let nir_normalized = if input.raw_nir_counts >= GLASS_MIN_SIGNAL_COUNTS {
        (((u128::from(input.raw_nir_counts) * 1_000_000_000_000)
            / u128::from(input.raw_integration_us))
            / u128::from(input.raw_gain_milli)) as u64
    } else {
        0
    };

    let (uv_valid, uv_normalized, raw_uv_counts, uv_timestamp_ms) = match input.uv {
        Some(uv)
            if (uv.flags & SATURATED) == 0 && uv.integration_us > 0 && uv.gain_milli > 0 =>
        {
            let norm = if uv.counts >= GLASS_MIN_SIGNAL_COUNTS {
                (((u128::from(uv.counts) * 1_000_000_000_000) / u128::from(uv.integration_us))
                    / u128::from(uv.gain_milli)) as u64
            } else {
                0
            };
            (true, norm, Some(uv.counts), Some(uv.timestamp_ms))
        }
        _ => (false, 0, None, None),
    };

    Ok(GlassSample {
        spectrum_values: *input.spectrum_values,
        photopic,
        blue,
        nir_normalized,
        uv_normalized,
        uv_valid,
        raw_nir_counts: input.raw_nir_counts,
        raw_uv_counts,
        u_prime_micro,
        v_prime_micro,
        millilux,
        timestamp_ms: input.spectrum_timestamp_ms,
        uv_timestamp_ms,
        model_id: input.spectrum_model_id,
        calibration_id: input.color_calibration_id,
    })
}

/// Normalizes a single glass preview spectrum (stage 01 / REFERENCE) onto [0, 1].
pub fn normalize_glass_preview(sample: &GlassSample) -> Vec<(u16, f64)> {
    let peak = sample
        .spectrum_values
        .iter()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);
    let denom = f64::from(peak);
    sample
        .spectrum_values
        .iter()
        .enumerate()
        .map(|(i, &v)| (380 + i as u16, f64::from(v) / denom))
        .collect()
}

/// Computes Q16 amplitude ratio for co-scaling live vs. reference glass spectra.
pub fn glass_amplitude_scale_q16(reference: &GlassSample, live: &GlassSample) -> u32 {
    let a = live.photopic / 65_535 + 1;
    let b = reference.photopic / 65_535 + 1;
    let mut ratio = (u128::from(live.millilux) * 65_536) / u128::from(reference.millilux);
    if ratio > u128::from(GLASS_MAX_SCALE_Q16) {
        ratio = u128::from(GLASS_MAX_SCALE_Q16);
    }
    ratio = (ratio * u128::from(b)) / u128::from(a);
    ratio.min(u128::from(GLASS_MAX_SCALE_Q16)) as u32
}

/// Compares a live glass sample against a captured bare-light reference sample.
/// Matches firmware `apps/hello/include/glass_display.h` (commit e77e32f).
pub fn compare_glass_samples(
    reference: &GlassSample,
    live: &GlassSample,
) -> Result<GlassComparison, GlassComparisonError> {
    if live.model_id != reference.model_id || live.calibration_id != reference.calibration_id {
        return Err(GlassComparisonError::ModelChanged);
    }

    let scale_q16 = glass_amplitude_scale_q16(reference, live);

    let vlt_tenths =
        ((1000u128 * u128::from(live.millilux)) / u128::from(reference.millilux)).min(9999) as i64;
    let vlt_percent = vlt_tenths as f64 / 10.0;

    let irr855_percent = if reference.nir_normalized > 0 && live.nir_normalized > 0 {
        let ratio = (1000u128 * u128::from(live.nir_normalized))
            / u128::from(reference.nir_normalized);
        let tenths = (1000i64 - ratio.min(10_999) as i64).clamp(-9999, 9999);
        Some(tenths as f64 / 10.0)
    } else {
        None
    };

    let uvr_percent = if reference.uv_valid
        && live.uv_valid
        && reference.uv_normalized > 0
        && live.uv_normalized > 0
    {
        let ratio = (1000u128 * u128::from(live.uv_normalized))
            / u128::from(reference.uv_normalized);
        let tenths = (1000i64 - ratio.min(10_999) as i64).clamp(-9999, 9999);
        Some(tenths as f64 / 10.0)
    } else {
        None
    };

    let blr_percent = if reference.blue > GLASS_MIN_BLUE_INTEGRAL {
        let ratio = ((1000u128 * u128::from(live.blue) * u128::from(scale_q16))
            / u128::from(reference.blue))
            >> 16;
        let tenths = (1000i64 - ratio.min(10_999) as i64).clamp(-9999, 9999);
        Some(tenths as f64 / 10.0)
    } else {
        None
    };

    let du = i64::from(live.u_prime_micro) - i64::from(reference.u_prime_micro);
    let dv = i64::from(live.v_prime_micro) - i64::from(reference.v_prime_micro);
    let delta_uv = (du as f64).hypot(dv as f64) / 1_000_000.0;

    let mut peak: u64 = 1;
    for i in 0..401 {
        peak = peak.max(u64::from(reference.spectrum_values[i]));
        let scaled_live = (u64::from(live.spectrum_values[i]) * u64::from(scale_q16)) >> 16;
        peak = peak.max(scaled_live);
    }
    let denom = peak as f64;
    let scale_f = f64::from(scale_q16) / 65_536.0;
    let mut reference_points = Vec::with_capacity(401);
    let mut live_points = Vec::with_capacity(401);
    for i in 0..401 {
        let nm = 380 + i as u16;
        reference_points.push((nm, f64::from(reference.spectrum_values[i]) / denom));
        let scaled = (f64::from(live.spectrum_values[i]) * scale_f / denom).min(1.0);
        live_points.push((nm, scaled));
    }

    Ok(GlassComparison {
        scale_q16,
        vlt_percent,
        irr855_percent,
        uvr_percent,
        blr_percent,
        delta_uv,
        reference_points,
        live_points,
    })
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    fn sample_input(
        spd: &[u16; 401],
        millilux: u32,
        nir: u32,
        uv: Option<u32>,
    ) -> GlassSampleInput<'_> {
        GlassSampleInput {
            spectrum_values: spd,
            spectrum_valid: true,
            spectrum_flags: 0,
            spectrum_timestamp_ms: 1000,
            spectrum_model_id: 1,
            color_timestamp_ms: 1000,
            color_flags: 0,
            color_x_micro: 312_700,
            color_y_micro: 329_000,
            tcs_millilux: Some(millilux),
            color_calibration_id: 1,
            raw_timestamp_ms: 1000,
            raw_flags: 0,
            raw_integration_us: 50_000,
            raw_gain_milli: 64_000,
            raw_nir_counts: nir,
            uv: uv.map(|counts| GlassUvInput {
                counts,
                integration_us: 50_000,
                gain_milli: 64_000,
                flags: 0,
                timestamp_ms: 1050,
            }),
        }
    }

    #[test]
    fn glass_scaling_and_metrics_match_firmware_tests() {
        let flat = [30_000u16; 401];
        let reference = build_glass_sample(&sample_input(&flat, 1_000_000, 1_000, Some(1_000)))
            .expect("valid reference");
        let live_half = build_glass_sample(&sample_input(&flat, 500_000, 200, Some(100)))
            .expect("valid live");

        let cmp = compare_glass_samples(&reference, &live_half).expect("comparison");
        assert_eq!(cmp.scale_q16, 32_768);
        assert_eq!(cmp.vlt_percent, 50.0);
        assert_eq!(cmp.irr855_percent, Some(80.0));
        assert_eq!(cmp.uvr_percent, Some(90.0));
        assert_eq!(cmp.blr_percent, Some(50.0));
        assert!(cmp.delta_uv < 1e-6);
        assert_eq!(cmp.reference_points.len(), 401);
        assert_eq!(cmp.live_points.len(), 401);
        assert!((cmp.reference_points[100].1 - 1.0).abs() < 1e-6);
        assert!((cmp.live_points[100].1 - 0.5).abs() < 1e-6);

        let live_75 = build_glass_sample(&sample_input(&flat, 750_000, 1_000, Some(1_000)))
            .expect("valid 75%");
        assert_eq!(glass_amplitude_scale_q16(&reference, &live_75), 49_152);
    }

    #[test]
    fn glass_rejects_weak_nir_uv_mismatch_saturation_and_model_change() {
        let flat = [30_000u16; 401];
        let weak = build_glass_sample(&sample_input(&flat, 1_000_000, 19, Some(19)))
            .expect("weak NIR/UV still valid sample");
        assert_eq!(weak.nir_normalized, 0);
        assert_eq!(weak.uv_normalized, 0);
        assert!(weak.uv_valid);

        let cmp_weak = compare_glass_samples(&weak, &weak).expect("compare weak");
        assert_eq!(cmp_weak.irr855_percent, None);
        assert_eq!(cmp_weak.uvr_percent, None);

        let mut mismatch = sample_input(&flat, 1_000_000, 1_000, None);
        mismatch.color_timestamp_ms = 999;
        assert_eq!(
            build_glass_sample(&mismatch),
            Err(GlassSampleError::TimestampMismatch)
        );

        let mut sat = sample_input(&flat, 1_000_000, 1_000, None);
        sat.raw_flags = 1;
        assert_eq!(build_glass_sample(&sat), Err(GlassSampleError::Saturated));

        let reference = build_glass_sample(&sample_input(&flat, 1_000_000, 1_000, None)).unwrap();
        let mut changed_input = sample_input(&flat, 500_000, 500, None);
        changed_input.spectrum_model_id = 2;
        let changed = build_glass_sample(&changed_input).unwrap();
        assert_eq!(
            compare_glass_samples(&reference, &changed),
            Err(GlassComparisonError::ModelChanged)
        );
    }

    #[test]
    fn glass_preserves_over_100_vlt_and_negative_rejection() {
        let flat = [30_000u16; 401];
        let reference =
            build_glass_sample(&sample_input(&flat, 500_000, 500, Some(500))).unwrap();
        let brighter =
            build_glass_sample(&sample_input(&flat, 600_000, 600, Some(600))).unwrap();
        let cmp = compare_glass_samples(&reference, &brighter).unwrap();
        assert_eq!(cmp.vlt_percent, 120.0);
        assert_eq!(cmp.irr855_percent, Some(-20.0));
        assert_eq!(cmp.uvr_percent, Some(-20.0));
        // Q16 scale_q16 = floor(1.2 * 65536) = 78643; floor(1000 * 78643 / 65536) = 1199 => -19.9%
        assert_eq!(cmp.blr_percent, Some(-19.9));
        // Co-scaled: brighter peaks at 1.0, reference sits proportionally lower (~0.833)
        assert!((cmp.live_points[100].1 - 1.0).abs() < 1e-3);
        assert!((cmp.reference_points[100].1 - (5.0 / 6.0)).abs() < 1e-3);
    }
}
