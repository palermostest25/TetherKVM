//! CPU colour conversion, used only off the display path (screenshots,
//! recording of raw formats, no-signal detection). Display conversion of
//! YUV formats happens in the GPU shader.

use crate::frame::GpuFormat;

#[inline]
fn clamp8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Limited-range YCbCr to RGB using integer coefficients (×256).
#[inline]
fn yuv_to_rgb(y: u8, u: u8, v: u8, bt709: bool) -> [u8; 3] {
    let c = (y as i32 - 16).max(0) * 298;
    let d = u as i32 - 128;
    let e = v as i32 - 128;
    if bt709 {
        [
            clamp8((c + 459 * e + 128) >> 8),
            clamp8((c - 55 * d - 136 * e + 128) >> 8),
            clamp8((c + 541 * d + 128) >> 8),
        ]
    } else {
        [
            clamp8((c + 409 * e + 128) >> 8),
            clamp8((c - 100 * d - 208 * e + 128) >> 8),
            clamp8((c + 516 * d + 128) >> 8),
        ]
    }
}

pub fn to_rgb(format: GpuFormat, w: u32, h: u32, data: &[u8], bt709: bool) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; w * h * 3];
    match format {
        GpuFormat::Rgba => {
            for (o, i) in out
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<4>().0)
            {
                o.copy_from_slice(&i[..3]);
            }
        }
        GpuFormat::Yuyv | GpuFormat::Uyvy => {
            let uyvy = format == GpuFormat::Uyvy;
            for row in 0..h {
                let src = &data[(row * w * 2).min(data.len())..((row + 1) * w * 2).min(data.len())];
                let dst = &mut out[row * w * 3..(row + 1) * w * 3];
                for (px, quad) in src.as_chunks::<4>().0.iter().enumerate() {
                    let (y0, u, y1, v) = if uyvy {
                        (quad[1], quad[0], quad[3], quad[2])
                    } else {
                        (quad[0], quad[1], quad[2], quad[3])
                    };
                    let a = yuv_to_rgb(y0, u, v, bt709);
                    let b = yuv_to_rgb(y1, u, v, bt709);
                    let o = px * 6;
                    if o + 6 <= dst.len() {
                        dst[o..o + 3].copy_from_slice(&a);
                        dst[o + 3..o + 6].copy_from_slice(&b);
                    }
                }
            }
        }
        GpuFormat::Nv12 => {
            let uv_off = w * h;
            let cw = w.div_ceil(2) * 2;
            for row in 0..h {
                for col in 0..w {
                    let y = data.get(row * w + col).copied().unwrap_or(16);
                    let uvi = uv_off + (row / 2) * cw + (col / 2) * 2;
                    let u = data.get(uvi).copied().unwrap_or(128);
                    let v = data.get(uvi + 1).copied().unwrap_or(128);
                    let p = yuv_to_rgb(y, u, v, bt709);
                    let o = (row * w + col) * 3;
                    out[o..o + 3].copy_from_slice(&p);
                }
            }
        }
    }
    out
}

/// Convert RGB to packed YUYV (BT.601 limited range). Used by the mock
/// source to exercise the raw-format path.
pub fn rgb_to_yuyv(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 2];
    let conv = |r: i32, g: i32, b: i32| -> (u8, u8, u8) {
        let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
        let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
        let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
        (clamp8(y), clamp8(u), clamp8(v))
    };
    for row in 0..h {
        for px in (0..w).step_by(2) {
            let i0 = (row * w + px) * 3;
            let i1 = (row * w + (px + 1).min(w - 1)) * 3;
            let (y0, u0, v0) = conv(rgb[i0] as i32, rgb[i0 + 1] as i32, rgb[i0 + 2] as i32);
            let (y1, u1, v1) = conv(rgb[i1] as i32, rgb[i1 + 1] as i32, rgb[i1 + 2] as i32);
            let o = (row * w + px) * 2;
            out[o] = y0;
            out[o + 1] = ((u0 as u16 + u1 as u16) / 2) as u8;
            out[o + 2] = y1;
            out[o + 3] = ((v0 as u16 + v1 as u16) / 2) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_roundtrip_is_close() {
        let colors: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [128, 128, 128]];
        for c in colors {
            let rgb: Vec<u8> = (0..4).flat_map(|_| c).collect();
            let yuyv = rgb_to_yuyv(&rgb, 2, 2);
            let back = to_rgb(GpuFormat::Yuyv, 2, 2, &yuyv, false);
            for (a, b) in back.iter().zip(rgb.iter()) {
                assert!((*a as i32 - *b as i32).abs() <= 6, "{c:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn short_buffers_do_not_panic() {
        let _ = to_rgb(GpuFormat::Yuyv, 64, 64, &[1, 2, 3], true);
        let _ = to_rgb(GpuFormat::Nv12, 63, 31, &[0; 10], true);
        let _ = to_rgb(GpuFormat::Uyvy, 3, 3, &[0; 18], false);
    }
}
