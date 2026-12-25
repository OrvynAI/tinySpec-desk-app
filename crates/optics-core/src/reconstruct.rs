//! Host-side bit-exact TinySpec C09 (V2-C02-E3-W8A16) spectral reconstruction
//! and Product V2 Poly2 photometric/colorimetric inference.
//!
//! Model tables in `../data/` are extracted from firmware baseline commit
//! `7c40cac` (`runtime/main/cnn_c02_models.h` and `boards/tinyspec-c3/product_v2_poly2.h`)
//! for `tinyspec-c3`. Pure numerical computation: no I/O, no global mutable state.

pub const C09_MODEL_ID: u32 = 2_026_120_109;
pub const PRODUCT_V2_CALIBRATION_ID: u32 = 20_261_203;
pub const TCS_CALIBRATION_ONE: u32 = 65_536;

/// Physical TCS3448 18-channel slots corresponding to the 11 visible model inputs:
/// F1(407), F2(424), FZ(450), F3(473), F4(516), FY(546), F5(560), FXL(596), F6(636), F7(687), F8(748).
pub const PRODUCT_V2_SLOTS: [usize; 11] = [12, 6, 0, 7, 8, 1, 15, 2, 9, 13, 14];

/// Physical 13 slots checked for saturation (11 visible + NIR + VIS).
const SATURATION_SLOTS_13: [usize; 13] = [12, 6, 0, 7, 8, 1, 15, 2, 9, 13, 14, 3, 4];

/// Ordered 12-channel layout (11 visible + 855nm NIR) mapped to 18-channel physical slots.
const ORDERED_12_SLOTS: [usize; 12] = [12, 6, 0, 7, 8, 1, 15, 2, 9, 13, 14, 3];

const PRODUCT_V2_GAINS: [f64; 13] = [
    0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0,
];
const PRODUCT_V2_TIMES: [u32; 12] = [
    50_040, 25_020, 10_008, 5_004, 2_502, 100_080, 200_160, 500_400, 1_000_800, 2_001_600,
    799_806, 5_004_000,
];
const PRODUCT_V2_LOG_MIN: f64 = 6.907_755_278_982_137;
const PRODUCT_V2_LOG_STEP: f64 = 0.000_786_050_262_483_077_1;

static C09_DATA: &[u8] = include_bytes!("../data/c09_models.bin");
static POLY2_DATA: &[u8] = include_bytes!("../data/poly2_color.bin");

#[derive(Debug, Clone, PartialEq)]
pub struct ReconstructedSpectrum {
    pub algorithm: &'static str,
    pub model_id: u32,
    pub calibration_applied: bool,
    pub points: Vec<(u16, f64)>,
    pub peak_nm: u16,
    pub direct_ra: Option<f64>,
    pub lux: Option<f64>,
    pub cct_k: Option<f64>,
    pub duv: Option<f64>,
    pub xy: Option<[f64; 2]>,
}

#[inline]
fn read_u32(buf: &[u8], byte_offset: usize) -> u32 {
    u32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
}

#[inline]
fn read_i32(buf: &[u8], byte_offset: usize) -> i32 {
    i32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
}

#[inline]
fn read_i16(buf: &[u8], byte_offset: usize) -> i16 {
    i16::from_le_bytes(buf[byte_offset..byte_offset + 2].try_into().unwrap())
}

#[inline]
fn read_f32(buf: &[u8], byte_offset: usize) -> f32 {
    f32::from_le_bytes(buf[byte_offset..byte_offset + 4].try_into().unwrap())
}

#[inline]
fn read_f64(buf: &[u8], byte_offset: usize) -> f64 {
    f64::from_le_bytes(buf[byte_offset..byte_offset + 8].try_into().unwrap())
}

#[inline]
fn rshift(v: i64, n: u32) -> i32 {
    let half = 1i64 << (n - 1);
    if v >= 0 {
        ((v + half) >> n) as i32
    } else {
        -((-v + half) >> n) as i32
    }
}

#[inline]
fn limit(x: i32, bits: u32, clips: &mut u32) -> i16 {
    let max = if bits == 8 { 127 } else { 32767 };
    if x > max {
        *clips += 1;
        return max as i16;
    }
    if x < -max {
        *clips += 1;
        return -max as i16;
    }
    x as i16
}

fn cnn_ratio_q30(mut value: u64, total: u64) -> i32 {
    if value <= (u64::MAX - total / 2) >> 30 {
        return (((value << 30) + total / 2) / total) as i32;
    }
    if value == total {
        return 1i32 << 30;
    }
    let mut ratio = 0u32;
    for _ in 0..30 {
        value <<= 1;
        ratio <<= 1;
        if value >= total {
            value -= total;
            ratio += 1;
        }
    }
    (ratio + u32::from(value.saturating_mul(2) >= total)) as i32
}

struct NodeView {
    w_off: usize,
    bias_off: usize,
    mul_off: usize,
    lut_off: usize,
    ni: usize,
    no: usize,
    conv: bool,
    bits: u32,
    gelu: bool,
}

impl NodeView {
    fn run(&self, x: &[i16], y: &mut [i16], clips: &mut u32) {
        let len = if self.conv { 51 } else { 1 };
        for o in 0..self.no {
            let bias = read_i32(C09_DATA, self.bias_off + o * 4);
            let mul = read_i32(C09_DATA, self.mul_off + o * 4);
            for j in 0..len {
                let mut acc = bias;
                for i in 0..self.ni {
                    if self.conv {
                        let base = (o * self.ni + i) * 5;
                        for k in 0..5 {
                            let p = j as isize + k as isize - 2;
                            if (0..51).contains(&p) {
                                let w = C09_DATA[self.w_off + base + k] as i8 as i32;
                                acc += w * i32::from(x[i * 51 + p as usize]);
                            }
                        }
                    } else {
                        let w = C09_DATA[self.w_off + o * self.ni + i] as i8 as i32;
                        acc += w * i32::from(x[i]);
                    }
                }
                let q = limit(rshift(i64::from(acc) * i64::from(mul), 24), self.bits, clips);
                let out_val = if !self.gelu {
                    q
                } else if self.bits == 8 {
                    read_i16(C09_DATA, self.lut_off + ((i32::from(q) + 127) as usize) * 2)
                } else {
                    let ux = (i32::from(q) + 32768) as usize;
                    let idx = ux >> 6;
                    let frac = (ux & 63) as i64;
                    let l0 = i64::from(read_i16(C09_DATA, self.lut_off + idx * 2));
                    let l1 = i64::from(read_i16(C09_DATA, self.lut_off + (idx + 1) * 2));
                    rshift(l0 * (64 - frac) + l1 * frac, 6) as i16
                };
                y[if self.conv { o * 51 + j } else { o }] = out_val;
            }
        }
    }
}

struct ModelOffsets {
    mean_off: usize,
    input_mul_off: usize,
    input_shift_off: usize,
    exp_mul: u32,
    ra_mul: i32,
    ra_offset: i32,
    nodes: [NodeView; 5],
    heads: [NodeView; 2],
    next_off: usize,
}

fn parse_model_offsets(start: usize) -> ModelOffsets {
    let mean_off = start;
    let input_mul_off = mean_off + 11 * 4;
    let input_shift_off = input_mul_off + 11 * 4;
    let exp_mul_off = input_shift_off + 11 * 4;
    let ra_mul_off = exp_mul_off + 4;
    let ra_offset_off = ra_mul_off + 4;
    let mut cur = ra_offset_off + 4;

    let mut next_node = |w_len: usize, ni: usize, no: usize, lut_len: usize, conv: bool, gelu: bool| {
        let w_off = cur;
        cur += w_len;
        let bias_off = cur;
        cur += no * 4;
        let mul_off = cur;
        cur += no * 4;
        let lut_off = cur;
        cur += lut_len * 2;
        NodeView {
            w_off,
            bias_off,
            mul_off,
            lut_off,
            ni,
            no,
            conv,
            bits: 16,
            gelu,
        }
    };

    let n0 = next_node(704, 11, 64, 1025, false, true);
    let n1 = next_node(4096, 64, 64, 1025, false, true);
    let n2 = next_node(13056, 64, 204, 1, false, false);
    let n3 = next_node(80, 4, 4, 1025, true, true);
    let n4 = next_node(20, 4, 1, 1, true, false);
    let h0 = next_node(6528, 204, 32, 1025, false, true);
    let h1 = next_node(32, 32, 1, 1, false, false);

    ModelOffsets {
        mean_off,
        input_mul_off,
        input_shift_off,
        exp_mul: read_u32(C09_DATA, exp_mul_off),
        ra_mul: read_i32(C09_DATA, ra_mul_off),
        ra_offset: read_i32(C09_DATA, ra_offset_off),
        nodes: [n0, n1, n2, n3, n4],
        heads: [h0, h1],
        next_off: cur,
    }
}

fn cnn_integer_dual(
    model: &ModelOffsets,
    raw: &[u32; 11],
    gain_q16: &[u32; 11],
    out: &mut [u32; 401],
    ra_milli: &mut i32,
    clips: &mut u32,
) -> bool {
    let mut total = 0u64;
    for i in 0..11 {
        total += u64::from(raw[i]) * u64::from(gain_q16[i]);
    }
    if total == 0 {
        return false;
    }

    *clips = 0;
    let mut input = [0i16; 11];
    for i in 0..11 {
        let v = u64::from(raw[i]) * u64::from(gain_q16[i]);
        let ratio = cnn_ratio_q30(v, total);
        let mean = read_i32(C09_DATA, model.mean_off + i * 4);
        let mul = read_i32(C09_DATA, model.input_mul_off + i * 4);
        let shift = read_u32(C09_DATA, model.input_shift_off + i * 4);
        input[i] = limit(
            rshift(i64::from(ratio - mean) * i64::from(mul), shift),
            model.nodes[0].bits,
            clips,
        );
    }

    let mut a = [0i16; 204];
    let mut b = [0i16; 204];
    model.nodes[0].run(&input, &mut a, clips);
    model.nodes[1].run(&a, &mut b, clips);
    model.nodes[2].run(&b, &mut a, clips);

    // Direct-Ra branch
    model.heads[0].run(&a, &mut b, clips);
    let mut ra_val = [0i16; 1];
    model.heads[1].run(&b, &mut ra_val, clips);
    *ra_milli = rshift(i64::from(ra_val[0]) * i64::from(model.ra_mul), 24) + model.ra_offset;

    model.nodes[3].run(&a, &mut b, clips);
    model.nodes[4].run(&b, &mut a, clips);

    let mut peak = a[0];
    for &val in &a[1..51] {
        if val > peak {
            peak = val;
        }
    }

    let mut sum = 0u64;
    for j in 0..401usize {
        let lo = j / 8;
        let hi = if lo < 50 { lo + 1 } else { 50 };
        let f = (j & 7) as i32;
        let q = rshift(i64::from(a[lo]) * i64::from(8 - f) + i64::from(a[hi]) * i64::from(f), 3);
        let d = i32::from(peak) - q;
        let idx = (rshift(i64::from(d) * i64::from(model.exp_mul), 24).max(0) as usize).min(8192);
        let exp_val = read_u32(C09_DATA, idx * 4);
        out[j] = exp_val;
        sum += u64::from(exp_val);
    }
    if sum == 0 {
        return false;
    }

    let reciprocal = (1u64 << 56) / sum;
    for slot in out.iter_mut() {
        *slot = (((u64::from(*slot) * reciprocal) + (1u64 << 31)) >> 32) as u32;
    }
    out[0] = out[0].saturating_mul(2);
    out[400] = out[400].saturating_mul(2);
    true
}

fn infer_poly2_color(
    channels_18: &[u16; 18],
    gain_milli: u32,
    integration_us: u32,
    factors: Option<&[u32; 13]>,
) -> (Option<f64>, Option<[f64; 2]>, Option<f64>, Option<f64>) {
    if integration_us == 0 {
        return (None, None, None, None);
    }
    let Some(gi) = PRODUCT_V2_GAINS
        .iter()
        .position(|&g| (g * 1000.0).round() as u32 == gain_milli)
    else {
        return (None, None, None, None);
    };
    if !PRODUCT_V2_TIMES.contains(&integration_us) {
        return (None, None, None, None);
    }

    let full = (((u64::from(integration_us) * 18_000) / 50_040).min(65_535)) as u16;
    for &slot in &SATURATION_SLOTS_13 {
        if channels_18[slot] >= full {
            return (None, None, None, None);
        }
    }

    let gain_table_off = 0usize;
    let lux_off = gain_table_off + 13 * 11 * 8;
    let lux_delta_off = lux_off + 77 * 8;
    let xyz_off = lux_delta_off + 77 * 8;
    let xyz_delta_off = xyz_off + 77 * 3 * 8;
    let uv_off = xyz_delta_off + 77 * 3 * 8;

    let mut features = [0.0f64; 77];
    let mut total = 0.0f64;
    let mut raw_total = 0u32;
    let denom = PRODUCT_V2_GAINS[gi] * (f64::from(integration_us) / 1000.0);
    for i in 0..11 {
        let raw = channels_18[PRODUCT_V2_SLOTS[i]];
        raw_total += u32::from(raw);
        let g_corr = read_f64(POLY2_DATA, gain_table_off + (gi * 11 + i) * 8);
        let mut val = (f64::from(raw) / denom) * g_corr;
        if let Some(cal) = factors {
            val *= f64::from(cal[i]) / f64::from(TCS_CALIBRATION_ONE);
        }
        features[i] = val;
        total += val;
    }
    if raw_total <= 30 || !total.is_finite() || total <= 0.0 {
        return (None, None, None, None);
    }
    for f in &mut features[..11] {
        *f /= total;
    }
    let mut n = 11;
    for i in 0..11 {
        for j in i..11 {
            features[n] = features[i] * features[j];
            n += 1;
        }
    }

    let mut l0 = 0.0f64;
    let mut ld = 0.0f64;
    let mut xyz = [0.0f64; 3];
    let mut delta = [0.0f64; 3];
    for i in 0..77 {
        let fi = features[i];
        l0 += fi * read_f64(POLY2_DATA, lux_off + i * 8);
        ld += fi * read_f64(POLY2_DATA, lux_delta_off + i * 8);
        for k in 0..3 {
            xyz[k] += fi * read_f64(POLY2_DATA, xyz_off + (i * 3 + k) * 8) * total;
            delta[k] += fi * read_f64(POLY2_DATA, xyz_delta_off + (i * 3 + k) * 8);
        }
    }

    let lux = if ld.is_finite() && (1.0 - ld).abs() > 1e-5 {
        let val = l0 * total / (1.0 - ld);
        (val.is_finite() && val > 0.0 && val * 1000.0 < (u32::MAX as f64) - 1.0).then_some(val)
    } else {
        None
    };

    let yscale = xyz[1].abs().max(1e-12);
    let mut sum = 0.0f64;
    for k in 0..3 {
        xyz[k] += yscale * delta[k];
        if !xyz[k].is_finite() || xyz[k] < 0.0 {
            return (lux, None, None, None);
        }
        sum += xyz[k];
    }
    if sum <= 0.0 || xyz[1] <= 0.0 {
        return (lux, None, None, None);
    }
    let xy = [xyz[0] / sum, xyz[1] / sum];

    // Planckian locus nearest point in CIE 1960 (u, v)
    let den = xyz[0] + 15.0 * xyz[1] + 3.0 * xyz[2];
    let u = 4.0 * xyz[0] / den;
    let v = 6.0 * xyz[1] / den;
    let mut best = f64::INFINITY;
    let mut nearest = 0usize;
    for i in 0..4096usize {
        let ui = f64::from(read_f32(POLY2_DATA, uv_off + i * 8));
        let vi = f64::from(read_f32(POLY2_DATA, uv_off + i * 8 + 4));
        let du = u - ui;
        let dv = v - vi;
        let d = du * du + dv * dv;
        if d < best {
            best = d;
            nearest = i;
        }
    }

    let candidates = [nearest.saturating_sub(1), nearest.min(4094)];
    let mut best_seg = f64::INFINITY;
    let mut cct = f64::NAN;
    let mut duv = f64::NAN;
    for a in candidates {
        let x = f64::from(read_f32(POLY2_DATA, uv_off + a * 8));
        let y = f64::from(read_f32(POLY2_DATA, uv_off + a * 8 + 4));
        let dx = f64::from(read_f32(POLY2_DATA, uv_off + (a + 1) * 8)) - x;
        let dy = f64::from(read_f32(POLY2_DATA, uv_off + (a + 1) * 8 + 4)) - y;
        let f = (((u - x) * dx + (v - y) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let eu = u - x - f * dx;
        let ev = v - y - f * dy;
        let d = eu * eu + ev * ev;
        if d < best_seg {
            best_seg = d;
            cct = (PRODUCT_V2_LOG_MIN + (a as f64 + f) * PRODUCT_V2_LOG_STEP).exp();
            duv = d.sqrt() * if ev >= 0.0 { 1.0 } else { -1.0 };
        }
    }

    let valid_cct = cct.is_finite()
        && duv.is_finite()
        && cct > 1000.0
        && cct < 25_000.0
        && duv.abs() <= 0.05;
    (
        lux,
        Some(xy),
        valid_cct.then_some(cct),
        valid_cct.then_some(duv),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconstructError {
    LowSignal { total: u32 },
    UnsupportedGain { gain_milli: u32 },
    Clipped { clips: u32 },
    ZeroOutput,
}

impl std::fmt::Display for ReconstructError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LowSignal { total } => write!(f, "Low signal (visible 11-ch sum = {total} < 300)"),
            Self::UnsupportedGain { gain_milli } => {
                write!(f, "Unsupported gain ({gain_milli} milli-x)")
            }
            Self::Clipped { clips } => write!(f, "Model input/layer clipped ({clips})"),
            Self::ZeroOutput => write!(f, "Zero spectral output"),
        }
    }
}

/// Reconstruct 380–780 nm relative SPD (401 points) and photometric/colorimetric
/// metrics from 18-channel TCS3448 raw counts, gain, integration time, and
/// optional per-device Q16.16 calibration factors (`0x61`), returning a detailed
/// error when reconstruction cannot be performed.
pub fn try_reconstruct_c09_spectrum(
    channels_18: &[u16; 18],
    gain_milli: u32,
    integration_us: u32,
    calibration_factors: Option<&[u32; 13]>,
) -> Result<ReconstructedSpectrum, ReconstructError> {
    let mut raw = [0u32; 11];
    let mut total = 0u32;
    for i in 0..11 {
        raw[i] = u32::from(channels_18[PRODUCT_V2_SLOTS[i]]);
        total += raw[i];
    }
    if total < 300 {
        return Err(ReconstructError::LowSignal { total });
    }

    let gain_table_off = 8193 * 4;
    let gain_milli_off = gain_table_off + 143 * 4;
    let gain_index = (0..13usize)
        .find(|&i| read_u32(C09_DATA, gain_milli_off + i * 4) == gain_milli)
        .ok_or(ReconstructError::UnsupportedGain { gain_milli })?;

    let mut model_gain = [0u32; 11];
    for i in 0..11 {
        let base = read_u32(C09_DATA, gain_table_off + (gain_index * 11 + i) * 4);
        model_gain[i] = match calibration_factors {
            Some(factors) => {
                (((u64::from(base) * u64::from(factors[i])) + u64::from(TCS_CALIBRATION_ONE / 2)) >> 16)
                    as u32
            }
            None => base,
        };
    }

    let mut cur = gain_milli_off + 13 * 4;
    let mut out = [0u32; 401];
    let mut temp = [0u32; 401];
    let mut ra_sum = 0i64;
    let mut total_clips = 0u32;

    for j in 0..3 {
        let model = parse_model_offsets(cur);
        cur = model.next_off;
        let mut ra = 0i32;
        let mut nclips = 0u32;
        let target = if j == 0 { &mut out } else { &mut temp };
        if !cnn_integer_dual(&model, &raw, &model_gain, target, &mut ra, &mut nclips) {
            return Err(ReconstructError::ZeroOutput);
        }
        total_clips += nclips;
        ra_sum += i64::from(ra);
        if j > 0 {
            for i in 0..401 {
                out[i] = out[i].saturating_add(temp[i]);
            }
        }
    }
    if total_clips > 0 {
        return Err(ReconstructError::Clipped { clips: total_clips });
    }

    let mut peak = 0u32;
    for slot in out.iter_mut() {
        *slot = (*slot + 1) / 3;
        if *slot > peak {
            peak = *slot;
        }
    }
    if peak == 0 {
        return Err(ReconstructError::ZeroOutput);
    }

    let direct_ra_milli = if ra_sum >= 0 {
        ((ra_sum + 1) / 3) as i32
    } else {
        -((-ra_sum + 1) / 3) as i32
    };
    let direct_ra = (direct_ra_milli > -100_000 && direct_ra_milli <= 105_000)
        .then_some(f64::from(direct_ra_milli) / 1000.0);

    let scale = (65_535u64 << 32) / u64::from(peak);
    let mut points = Vec::with_capacity(401);
    let mut peak_u16 = 0u16;
    let mut peak_nm = 380u16;
    for (i, &v) in out.iter().enumerate() {
        let u16_val = (((u64::from(v) * scale) + (1u64 << 31)) >> 32) as u16;
        let nm = 380 + i as u16;
        if u16_val > peak_u16 {
            peak_u16 = u16_val;
            peak_nm = nm;
        }
        points.push((nm, f64::from(u16_val) / 65_535.0));
    }

    let (lux, xy, cct_k, duv) =
        infer_poly2_color(channels_18, gain_milli, integration_us, calibration_factors);

    Ok(ReconstructedSpectrum {
        algorithm: "tinyspec-host-c09",
        model_id: C09_MODEL_ID,
        calibration_applied: calibration_factors.is_some(),
        points,
        peak_nm,
        direct_ra,
        lux,
        cct_k,
        duv,
        xy,
    })
}

pub fn reconstruct_c09_spectrum(
    channels_18: &[u16; 18],
    gain_milli: u32,
    integration_us: u32,
    calibration_factors: Option<&[u32; 13]>,
) -> Option<ReconstructedSpectrum> {
    try_reconstruct_c09_spectrum(channels_18, gain_milli, integration_us, calibration_factors).ok()
}

pub fn try_reconstruct_c09_from_ordered_12(
    channels_12: &[u16; 12],
    gain_milli: u32,
    integration_us: u32,
    calibration_factors: Option<&[u32; 13]>,
) -> Result<ReconstructedSpectrum, ReconstructError> {
    let mut channels_18 = [0u16; 18];
    for (idx, &slot) in ORDERED_12_SLOTS.iter().enumerate() {
        channels_18[slot] = channels_12[idx];
    }
    try_reconstruct_c09_spectrum(&channels_18, gain_milli, integration_us, calibration_factors)
}

/// Convenience wrapper for Studio's wavelength-ordered 12-channel readings
/// (407..748 nm + 855 nm NIR).
pub fn reconstruct_c09_from_ordered_12(
    channels_12: &[u16; 12],
    gain_milli: u32,
    integration_us: u32,
    calibration_factors: Option<&[u32; 13]>,
) -> Option<ReconstructedSpectrum> {
    try_reconstruct_c09_from_ordered_12(channels_12, gain_milli, integration_us, calibration_factors).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_white_18() -> [u16; 18] {
        // Typical white-light TCS3448 channel distribution matching C09 input mean proportions.
        let ordered = [
            360, 490, 850, 690, 1240, 1720, 450, 1750, 1660, 1130, 410, 180,
        ];
        let mut raw = [0u16; 18];
        for (i, &slot) in ORDERED_12_SLOTS.iter().enumerate() {
            raw[slot] = ordered[i];
        }
        raw
    }

    #[test]
    fn reconstructs_401_point_spd_and_color_metrics() {
        let raw = sample_white_18();
        let rec = reconstruct_c09_spectrum(&raw, 16_000, 50_040, None).expect("valid reconstruction");
        assert_eq!(rec.algorithm, "tinyspec-host-c09");
        assert_eq!(rec.model_id, C09_MODEL_ID);
        assert!(!rec.calibration_applied);
        assert_eq!(rec.points.len(), 401);
        assert_eq!(rec.points[0].0, 380);
        assert_eq!(rec.points[400].0, 780);
        assert_eq!(rec.peak_nm, 608);
        assert_eq!(rec.direct_ra, Some(97.605));
        let max_val = rec.points.iter().map(|p| p.1).fold(0.0, f64::max);
        assert!((max_val - 1.0).abs() < 1e-4);
        assert!(rec.lux.unwrap() > 0.0);
        assert!(rec.cct_k.unwrap() > 1500.0 && rec.cct_k.unwrap() < 12_000.0);
        assert!(rec.direct_ra.is_some());
    }

    #[test]
    fn ordered_12_matches_raw_18_exactly() {
        let ordered = [
            360u16, 490, 850, 690, 1240, 1720, 450, 1750, 1660, 1130, 410, 180,
        ];
        let raw = sample_white_18();
        let r18 = reconstruct_c09_spectrum(&raw, 16_000, 50_040, None).unwrap();
        let r12 = reconstruct_c09_from_ordered_12(&ordered, 16_000, 50_040, None).unwrap();
        assert_eq!(r18, r12);
    }

    #[test]
    fn calibration_factors_adjust_reconstruction() {
        let raw = sample_white_18();
        let uncal = reconstruct_c09_spectrum(&raw, 16_000, 50_040, None).unwrap();
        let mut factors = [TCS_CALIBRATION_ONE; 13];
        factors[2] = (TCS_CALIBRATION_ONE as f64 * 1.35) as u32; // boost blue FZ
        let cal = reconstruct_c09_spectrum(&raw, 16_000, 50_040, Some(&factors)).unwrap();
        assert!(cal.calibration_applied);
        assert_ne!(uncal.points, cal.points);
        assert!(cal.cct_k.unwrap() > uncal.cct_k.unwrap());
    }

    #[test]
    fn rejects_low_signal_and_unknown_gain() {
        let zero = [0u16; 18];
        assert!(reconstruct_c09_spectrum(&zero, 16_000, 50_040, None).is_none());
        let raw = sample_white_18();
        assert!(reconstruct_c09_spectrum(&raw, 12_345, 50_040, None).is_none());
    }
}
