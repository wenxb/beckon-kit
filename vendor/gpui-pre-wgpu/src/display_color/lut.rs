//! ICC v2/v4 1D Tone Response Curve (TRC) parsing and sRGB-to-display LUT generation.

const LUT_STEPS: usize = 512;
pub(crate) const LUT_LEN: usize = LUT_STEPS + 1;
const IDENTITY_THRESHOLD: f32 = 0.25 / 255.0;
const MAX_ICC_TAGS: usize = 256;
const MAX_CURV_ENTRIES: usize = 65536;

/// Pre-baked 513-entry per-channel 1D LUT mapping encoded sRGB `[0, 1]` to
/// display-encoded RGB `[0, 1]` using the monitor ICC profile's `rTRC`/`gTRC`/`bTRC`.
#[derive(Clone, Debug)]
pub struct DisplayColorLut {
    pub(crate) table: [[f32; 4]; LUT_LEN],
    fingerprint: u64,
}

impl PartialEq for DisplayColorLut {
    fn eq(&self, other: &Self) -> bool {
        self.fingerprint == other.fingerprint && self.table == other.table
    }
}

impl Eq for DisplayColorLut {}

impl DisplayColorLut {
    /// Parses an ICC v2/v4 RGB display profile's `rTRC`, `gTRC`, and `bTRC` tags.
    ///
    /// Returns `None` if the bytes are invalid, not an RGB profile, or already
    /// match sRGB within `0.25 / 255` across all channels.
    pub fn from_icc_profile(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 132 || &bytes[16..20] != b"RGB " {
            return None;
        }
        let tag_count = (u32_be(bytes, 128)? as usize).min(MAX_ICC_TAGS);
        let mut r_span = None;
        let mut g_span = None;
        let mut b_span = None;

        for i in 0..tag_count {
            let entry = 132 + i * 12;
            if entry + 12 > bytes.len() {
                break;
            }
            let sig = &bytes[entry..entry + 4];
            let offset = u32_be(bytes, entry + 4)? as usize;
            let length = u32_be(bytes, entry + 8)? as usize;
            let end = offset.checked_add(length)?;
            if end > bytes.len() {
                continue;
            }
            match sig {
                b"rTRC" => r_span = Some((offset, end)),
                b"gTRC" => g_span = Some((offset, end)),
                b"bTRC" => b_span = Some((offset, end)),
                _ => {}
            }
        }

        let (r_s, r_e) = r_span?;
        let (g_s, g_e) = g_span?;
        let (b_s, b_e) = b_span?;

        let r_trc = parse_trc_tag(&bytes[r_s..r_e])?;
        let g_trc = if (g_s, g_e) == (r_s, r_e) {
            r_trc.clone()
        } else {
            parse_trc_tag(&bytes[g_s..g_e])?
        };
        let b_trc = if (b_s, b_e) == (r_s, r_e) {
            r_trc.clone()
        } else if (b_s, b_e) == (g_s, g_e) {
            g_trc.clone()
        } else {
            parse_trc_tag(&bytes[b_s..b_e])?
        };

        Self::from_curves(&r_trc, &g_trc, &b_trc)
    }

    /// Builds a 1D LUT from a single pure power gamma (e.g. `2.2`).
    ///
    /// Returns `None` if `gamma` is invalid or matches sRGB closely enough to bypass.
    pub fn from_gamma(gamma: f64) -> Option<Self> {
        if !gamma.is_finite() || gamma <= 0.01 || gamma >= 20.0 {
            return None;
        }
        let curve = TrcCurve::Gamma(gamma);
        Self::from_curves(&curve, &curve, &curve)
    }

    fn from_curves(r: &TrcCurve, g: &TrcCurve, b: &TrcCurve) -> Option<Self> {
        let mut table = [[0.0_f32; 4]; LUT_LEN];
        let mut max_delta = 0.0_f32;
        for (i, slot) in table.iter_mut().enumerate() {
            let srgb = i as f64 / LUT_STEPS as f64;
            let linear = srgb_to_linear(srgb);
            let rr = r.invert(linear) as f32;
            let gg = g.invert(linear) as f32;
            let bb = b.invert(linear) as f32;
            let base = srgb as f32;
            max_delta = max_delta
                .max((rr - base).abs())
                .max((gg - base).abs())
                .max((bb - base).abs());
            *slot = [rr, gg, bb, 1.0];
        }
        if max_delta < IDENTITY_THRESHOLD {
            return None;
        }
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for row in &table {
            for &ch in &row[..3] {
                for byte in ch.to_bits().to_le_bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
        Some(Self {
            table,
            fingerprint: hash,
        })
    }
}

pub(crate) fn identity_lut_rows() -> [[f32; 4]; LUT_LEN] {
    let mut lut = [[0.0_f32; 4]; LUT_LEN];
    for (i, slot) in lut.iter_mut().enumerate() {
        let v = i as f32 / LUT_STEPS as f32;
        *slot = [v, v, v, 1.0];
    }
    lut
}

#[derive(Clone, Debug)]
enum TrcCurve {
    Linear,
    Gamma(f64),
    Parametric { func_type: u16, params: [f64; 7] },
    Table(Vec<f64>),
}

impl TrcCurve {
    fn invert(&self, y: f64) -> f64 {
        let y = y.clamp(0.0, 1.0);
        let raw = match self {
            Self::Linear => y,
            Self::Gamma(g) => {
                if y <= 0.0 {
                    0.0
                } else {
                    y.powf(1.0 / *g)
                }
            }
            Self::Parametric { func_type, params } => invert_parametric(*func_type, params, y),
            Self::Table(vals) => invert_table(vals, y),
        };
        if raw.is_finite() {
            raw.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

fn invert_parametric(func_type: u16, p: &[f64; 7], y: f64) -> f64 {
    let [g, a, b, c, d, e, f] = *p;
    match func_type {
        0 => {
            if y <= 0.0 {
                0.0
            } else {
                y.powf(1.0 / g)
            }
        }
        1 => {
            if a <= 0.0 {
                0.0
            } else if y <= 0.0 {
                (-b / a).max(0.0)
            } else {
                (y.powf(1.0 / g) - b) / a
            }
        }
        2 => {
            if a <= 0.0 {
                0.0
            } else if y <= c {
                (-b / a).max(0.0)
            } else {
                ((y - c).powf(1.0 / g) - b) / a
            }
        }
        3 => {
            let yd = c * d;
            if y <= yd {
                if c > 0.0 { y / c } else { 0.0 }
            } else if a > 0.0 {
                (y.powf(1.0 / g) - b) / a
            } else {
                0.0
            }
        }
        4 => {
            let yd = c * d + f;
            if y <= yd {
                if c > 0.0 { (y - f) / c } else { d }
            } else if a > 0.0 {
                ((y - e).max(0.0).powf(1.0 / g) - b) / a
            } else {
                0.0
            }
        }
        _ => y,
    }
}

fn invert_table(vals: &[f64], y: f64) -> f64 {
    if vals.len() < 2 {
        return y;
    }
    let last = vals.len() - 1;
    if y <= vals[0] {
        return 0.0;
    }
    if y >= vals[last] {
        return 1.0;
    }
    let hi = vals.partition_point(|&v| v < y).clamp(1, last);
    let lo = hi - 1;
    let y0 = vals[lo];
    let y1 = vals[hi];
    let span = y1 - y0;
    let frac = if span > 1e-12 {
        ((y - y0) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (lo as f64 + frac) / last as f64
}

fn parse_trc_tag(tag: &[u8]) -> Option<TrcCurve> {
    if tag.len() < 12 {
        return None;
    }
    match &tag[0..4] {
        b"para" => {
            let func_type = u16_be(tag, 8)?;
            let param_count = match func_type {
                0 => 1,
                1 => 3,
                2 => 4,
                3 => 5,
                4 => 7,
                _ => return None,
            };
            if tag.len() < 12 + param_count * 4 {
                return None;
            }
            let mut params = [0.0_f64; 7];
            for (i, slot) in params.iter_mut().take(param_count).enumerate() {
                *slot = i32_be(tag, 12 + i * 4)? as f64 / 65536.0;
            }
            if !params[0].is_finite() || params[0] <= 0.01 || params[0] >= 20.0 {
                return None;
            }
            Some(TrcCurve::Parametric { func_type, params })
        }
        b"curv" => {
            let count = u32_be(tag, 8)? as usize;
            if count == 0 {
                return Some(TrcCurve::Linear);
            }
            if count == 1 {
                if tag.len() < 14 {
                    return None;
                }
                let gamma = f64::from(u16_be(tag, 12)?) / 256.0;
                if !gamma.is_finite() || gamma <= 0.01 || gamma >= 20.0 {
                    return None;
                }
                return Some(TrcCurve::Gamma(gamma));
            }
            if count > MAX_CURV_ENTRIES || tag.len() < 12 + count * 2 {
                return None;
            }
            let mut vals = Vec::with_capacity(count);
            let mut prev = 0.0_f64;
            for i in 0..count {
                let v = (f64::from(u16_be(tag, 12 + i * 2)?) / 65535.0).max(prev);
                prev = v;
                vals.push(v);
            }
            if vals.last().copied().unwrap_or(0.0) <= vals[0] {
                return None;
            }
            Some(TrcCurve::Table(vals))
        }
        _ => None,
    }
}

#[inline]
fn srgb_to_linear(u: f64) -> f64 {
    if u <= 0.04045 {
        u / 12.92
    } else {
        ((u + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn u16_be(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_be_bytes(slice))
}

#[inline]
fn u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(slice))
}

#[inline]
fn i32_be(bytes: &[u8], offset: usize) -> Option<i32> {
    let slice: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(i32::from_be_bytes(slice))
}
