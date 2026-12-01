//! Frame and format types shared by the capture backends and the renderer.

use std::fmt;
use std::time::Instant;

/// Pixel formats delivered by capture devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Mjpeg,
    /// Packed 4:2:2, byte order Y0 U Y1 V ("YUY2").
    Yuyv,
    /// Packed 4:2:2, byte order U Y0 V Y1 (macOS '2vuy').
    Uyvy,
    /// Planar Y followed by interleaved UV at quarter resolution.
    Nv12,
    Rgb24,
    Bgra,
}

impl PixelFormat {
    pub fn label(self) -> &'static str {
        match self {
            PixelFormat::Mjpeg => "MJPEG",
            PixelFormat::Yuyv => "YUY2",
            PixelFormat::Uyvy => "UYVY",
            PixelFormat::Nv12 => "NV12",
            PixelFormat::Rgb24 => "RGB24",
            PixelFormat::Bgra => "BGRA",
        }
    }
    pub fn is_compressed(self) -> bool {
        self == PixelFormat::Mjpeg
    }
    /// Expected size of an uncompressed frame.
    pub fn frame_size(self, w: u32, h: u32) -> Option<usize> {
        let (w, h) = (w as usize, h as usize);
        Some(match self {
            PixelFormat::Mjpeg => return None,
            PixelFormat::Yuyv | PixelFormat::Uyvy => w * h * 2,
            PixelFormat::Nv12 => w * h + (w.div_ceil(2) * 2) * h.div_ceil(2),
            PixelFormat::Rgb24 => w * h * 3,
            PixelFormat::Bgra => w * h * 4,
        })
    }
}

impl fmt::Display for PixelFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A capture mode offered by a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Frames per second (rounded); 0 when unknown.
    pub fps: u32,
    pub format: PixelFormat,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.fps > 0 {
            write!(
                f,
                "{}×{} @ {} fps {}",
                self.width, self.height, self.fps, self.format
            )
        } else {
            write!(f, "{}×{} {}", self.width, self.height, self.format)
        }
    }
}

/// Formats the renderer uploads directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuFormat {
    Rgba,
    Yuyv,
    Uyvy,
    Nv12,
}

/// A frame ready for display.
pub struct VideoFrame {
    pub format: GpuFormat,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub seq: u64,
    pub captured_at: Instant,
    /// Use BT.709 (HD) instead of BT.601 coefficients for YUV formats.
    pub bt709: bool,
}

impl VideoFrame {
    /// Convert to tightly packed RGB8 (for screenshots).
    pub fn to_rgb(&self) -> Vec<u8> {
        crate::convert::to_rgb(self.format, self.width, self.height, &self.data, self.bt709)
    }
}

impl fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "VideoFrame({:?} {}x{} #{})",
            self.format, self.width, self.height, self.seq
        )
    }
}
