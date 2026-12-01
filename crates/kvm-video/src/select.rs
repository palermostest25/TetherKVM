//! Capture mode negotiation.

use kvm_core::settings::FormatPreference;

use crate::frame::{Mode, PixelFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModeRequest {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub format: FormatPreference,
}

fn format_ok(pref: FormatPreference, f: PixelFormat) -> bool {
    match pref {
        FormatPreference::Auto => true,
        FormatPreference::Mjpeg => f == PixelFormat::Mjpeg,
        FormatPreference::Yuyv => matches!(f, PixelFormat::Yuyv | PixelFormat::Uyvy),
        FormatPreference::Nv12 => f == PixelFormat::Nv12,
    }
}

/// Raw formats avoid decoding entirely and are preferred on ties.
fn format_rank(f: PixelFormat) -> u32 {
    match f {
        PixelFormat::Nv12 | PixelFormat::Yuyv | PixelFormat::Uyvy => 3,
        PixelFormat::Mjpeg => 2,
        PixelFormat::Bgra | PixelFormat::Rgb24 => 1,
    }
}

/// Pick the best mode.
///
/// Policy for automatic selection: a smooth frame rate matters most for a
/// KVM (≥ 30 fps when the device can do it), then resolution up to 1080p
/// (larger modes cost bandwidth and latency for little benefit on a typical
/// laptop screen), then frame rate up to 60, then a raw format to skip JPEG
/// decoding. Explicit requests are honoured as closely as possible.
pub fn select_mode(modes: &[Mode], req: &ModeRequest) -> Option<Mode> {
    let candidates: Vec<&Mode> = modes
        .iter()
        .filter(|m| format_ok(req.format, m.format))
        .collect();
    let candidates = if candidates.is_empty() {
        modes.iter().collect()
    } else {
        candidates
    };
    if candidates.is_empty() {
        return None;
    }
    if let (Some(w), Some(h)) = (req.width, req.height) {
        let exact: Vec<&&Mode> = candidates
            .iter()
            .filter(|m| m.width == w && m.height == h)
            .collect();
        if !exact.is_empty() {
            let want_fps = req.fps.unwrap_or(60);
            return exact
                .into_iter()
                .max_by_key(|m| {
                    let fps_score = if m.fps == 0 {
                        0
                    } else if m.fps <= want_fps {
                        m.fps * 10
                    } else {
                        want_fps * 10 - (m.fps - want_fps)
                    };
                    (fps_score, format_rank(m.format))
                })
                .map(|m| **m);
        }
        // Closest area otherwise.
        let target = (w as i64) * (h as i64);
        return candidates
            .iter()
            .min_by_key(|m| {
                (
                    ((m.width as i64) * (m.height as i64) - target).abs(),
                    u32::MAX - m.fps,
                )
            })
            .map(|m| **m);
    }
    const CAP_PIXELS: u64 = 1920 * 1080;
    let fps_floor = 30;
    let best_fps = candidates.iter().map(|m| m.fps.min(60)).max().unwrap_or(0);
    let floor = fps_floor.min(best_fps);
    candidates
        .iter()
        .filter(|m| m.fps.min(60) >= floor)
        .max_by_key(|m| {
            let px = (m.width as u64) * (m.height as u64);
            // Above the cap, smaller is better (so 1080p beats 4K).
            let res_score = if px <= CAP_PIXELS {
                px
            } else {
                CAP_PIXELS.saturating_sub(px - CAP_PIXELS) / 2
            };
            let fps = match req.fps {
                Some(f) => u32::MAX - m.fps.abs_diff(f),
                None => m.fps.min(60),
            };
            (res_score, fps, format_rank(m.format))
        })
        .map(|m| **m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(w: u32, h: u32, fps: u32, format: PixelFormat) -> Mode {
        Mode {
            width: w,
            height: h,
            fps,
            format,
        }
    }

    /// Typical MS2109 mode list.
    fn ms2109() -> Vec<Mode> {
        vec![
            m(1920, 1080, 30, PixelFormat::Mjpeg),
            m(1280, 720, 60, PixelFormat::Mjpeg),
            m(1280, 720, 30, PixelFormat::Mjpeg),
            m(640, 480, 60, PixelFormat::Mjpeg),
            m(1920, 1080, 5, PixelFormat::Yuyv),
            m(1280, 720, 10, PixelFormat::Yuyv),
            m(640, 480, 30, PixelFormat::Yuyv),
        ]
    }

    #[test]
    fn auto_prefers_1080p30_mjpeg_on_ms2109() {
        let s = select_mode(&ms2109(), &ModeRequest::default()).unwrap();
        assert_eq!(s, m(1920, 1080, 30, PixelFormat::Mjpeg));
    }

    #[test]
    fn auto_prefers_raw_1080p60_on_usb3_card() {
        let modes = vec![
            m(3840, 2160, 30, PixelFormat::Mjpeg),
            m(1920, 1080, 60, PixelFormat::Mjpeg),
            m(1920, 1080, 60, PixelFormat::Yuyv),
            m(1920, 1080, 60, PixelFormat::Nv12),
        ];
        let s = select_mode(&modes, &ModeRequest::default()).unwrap();
        assert_eq!((s.width, s.height, s.fps), (1920, 1080, 60));
        assert!(matches!(s.format, PixelFormat::Yuyv | PixelFormat::Nv12));
    }

    #[test]
    fn explicit_request_and_format_filter() {
        let req = ModeRequest {
            width: Some(1280),
            height: Some(720),
            fps: Some(30),
            format: FormatPreference::Auto,
        };
        assert_eq!(
            select_mode(&ms2109(), &req).unwrap(),
            m(1280, 720, 30, PixelFormat::Mjpeg)
        );
        let req = ModeRequest {
            width: Some(1280),
            height: Some(720),
            fps: None,
            format: FormatPreference::Yuyv,
        };
        assert_eq!(
            select_mode(&ms2109(), &req).unwrap(),
            m(1280, 720, 10, PixelFormat::Yuyv)
        );
        let req = ModeRequest {
            format: FormatPreference::Yuyv,
            ..Default::default()
        };
        assert_eq!(
            select_mode(&ms2109(), &req).unwrap(),
            m(640, 480, 30, PixelFormat::Yuyv)
        );
        // Unavailable size: closest.
        let req = ModeRequest {
            width: Some(1366),
            height: Some(768),
            ..Default::default()
        };
        assert_eq!(select_mode(&ms2109(), &req).unwrap().width, 1280);
    }

    #[test]
    fn unknown_fps_and_empty() {
        assert!(select_mode(&[], &ModeRequest::default()).is_none());
        let s = select_mode(
            &[m(800, 600, 0, PixelFormat::Yuyv)],
            &ModeRequest::default(),
        )
        .unwrap();
        assert_eq!(s.width, 800);
    }
}
