//! Detection of the capture card's "no signal" screen.
//!
//! MS2109/MS2130 cards output seven vertical colour bars when no HDMI signal
//! is present (white, yellow, cyan, green, magenta, red, blue). Ported from
//! DezKVM-Go's browser implementation: sample three rows, find the content
//! bounds (cards may pillarbox the pattern) and compare each bar's centre.

use crate::frame::{GpuFormat, VideoFrame};

const EXPECTED: [[u8; 3]; 7] = [
    [255, 255, 255],
    [255, 255, 0],
    [0, 234, 255],
    [0, 234, 0],
    [255, 32, 255],
    [255, 32, 0],
    [0, 24, 255],
];
const TOLERANCE: i32 = 45;
const BLACK: u8 = 30;

fn pixel(f: &VideoFrame, x: u32, y: u32) -> [u8; 3] {
    let w = f.width as usize;
    let (x, y) = (x as usize, y as usize);
    let get = |i: usize| f.data.get(i).copied().unwrap_or(0);
    match f.format {
        GpuFormat::Rgba => {
            let i = (y * w + x) * 4;
            [get(i), get(i + 1), get(i + 2)]
        }
        GpuFormat::Yuyv | GpuFormat::Uyvy => {
            let base = (y * w + (x & !1)) * 2;
            let q = [get(base), get(base + 1), get(base + 2), get(base + 3)];
            let (yy, u, v) = if f.format == GpuFormat::Uyvy {
                (if x & 1 == 0 { q[1] } else { q[3] }, q[0], q[2])
            } else {
                (if x & 1 == 0 { q[0] } else { q[2] }, q[1], q[3])
            };
            let rgb = crate::convert::to_rgb(GpuFormat::Yuyv, 2, 1, &[yy, u, yy, v], f.bt709);
            [rgb[0], rgb[1], rgb[2]]
        }
        GpuFormat::Nv12 => {
            let h = f.height as usize;
            let cw = w.div_ceil(2) * 2;
            let yy = get(y * w + x);
            let uvi = w * h + (y / 2) * cw + (x / 2) * 2;
            let rgb = crate::convert::to_rgb(
                GpuFormat::Yuyv,
                2,
                1,
                &[yy, get(uvi), yy, get(uvi + 1)],
                f.bt709,
            );
            [rgb[0], rgb[1], rgb[2]]
        }
    }
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= TOLERANCE)
}

fn bright(p: [u8; 3]) -> bool {
    p.iter().any(|&c| c > BLACK)
}

pub fn is_no_signal_pattern(f: &VideoFrame) -> bool {
    if f.width < 16 || f.height < 16 {
        return false;
    }
    for frac in [0.25, 0.5, 0.75] {
        let y = (f.height as f64 * frac) as u32;
        let left = (0..f.width).find(|&x| bright(pixel(f, x, y)));
        let right = (0..f.width).rev().find(|&x| bright(pixel(f, x, y)));
        let (Some(l), Some(r)) = (left, right) else {
            return false;
        };
        let content = r - l + 1;
        if content < f.width / 4 {
            return false;
        }
        let stripe = content as f64 / 7.0;
        for (i, exp) in EXPECTED.iter().enumerate() {
            let x = (l as f64 + stripe * i as f64 + stripe / 2.0) as u32;
            if !close(pixel(f, x.min(f.width - 1), y), *exp) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn frame_from_rgb(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> VideoFrame {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c = f(x, y);
                data.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        VideoFrame {
            format: GpuFormat::Rgba,
            width: w,
            height: h,
            data,
            seq: 0,
            captured_at: Instant::now(),
            bt709: false,
        }
    }

    #[test]
    fn detects_bars_including_pillarboxed() {
        let bars = |x0: u32, x1: u32| {
            move |x: u32, _y: u32| {
                if x < x0 || x >= x1 {
                    [0, 0, 0]
                } else {
                    EXPECTED[((x - x0) * 7 / (x1 - x0)) as usize]
                }
            }
        };
        assert!(is_no_signal_pattern(&frame_from_rgb(140, 40, bars(0, 140))));
        assert!(is_no_signal_pattern(&frame_from_rgb(
            200,
            40,
            bars(30, 170)
        )));
    }

    #[test]
    fn rejects_normal_content() {
        assert!(!is_no_signal_pattern(&frame_from_rgb(140, 40, |x, y| [
            (x * 2) as u8,
            (y * 5) as u8,
            90
        ])));
        assert!(!is_no_signal_pattern(&frame_from_rgb(140, 40, |_, _| [
            0, 0, 0
        ])));
        assert!(!is_no_signal_pattern(&frame_from_rgb(4, 4, |_, _| [
            255, 255, 255
        ])));
    }

    #[test]
    fn works_on_yuyv() {
        let rgb: Vec<u8> = (0..40u32)
            .flat_map(|_| (0..140u32).flat_map(|x| EXPECTED[(x * 7 / 140) as usize]))
            .collect();
        let yuyv = crate::convert::rgb_to_yuyv(&rgb, 140, 40);
        let f = VideoFrame {
            format: GpuFormat::Yuyv,
            width: 140,
            height: 40,
            data: yuyv,
            seq: 0,
            captured_at: Instant::now(),
            bt709: false,
        };
        assert!(is_no_signal_pattern(&f));
    }
}
