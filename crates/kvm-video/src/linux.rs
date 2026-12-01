//! Video4Linux2 capture backend (memory-mapped streaming).

use std::path::Path;
use std::time::Duration;

use kvm_core::identity::VideoDeviceRef;
use v4l::buffer::Type;
use v4l::io::mmap::Stream as MmapStream;
use v4l::io::traits::{CaptureStream as V4lCapture, Stream as V4lStream};
use v4l::video::Capture;
use v4l::{Device, FourCC};

use crate::backend::{CaptureError, CaptureStream};
use crate::frame::{Mode, PixelFormat};

fn fourcc_to_format(f: &FourCC) -> Option<PixelFormat> {
    Some(match &f.repr {
        b"MJPG" | b"JPEG" => PixelFormat::Mjpeg,
        b"YUYV" | b"YUY2" => PixelFormat::Yuyv,
        b"UYVY" => PixelFormat::Uyvy,
        b"NV12" => PixelFormat::Nv12,
        b"RGB3" => PixelFormat::Rgb24,
        _ => return None,
    })
}

fn format_to_fourcc(f: PixelFormat) -> FourCC {
    FourCC::new(match f {
        PixelFormat::Mjpeg => b"MJPG",
        PixelFormat::Yuyv => b"YUYV",
        PixelFormat::Uyvy => b"UYVY",
        PixelFormat::Nv12 => b"NV12",
        PixelFormat::Rgb24 => b"RGB3",
        PixelFormat::Bgra => b"BGR4",
    })
}

fn map_io(e: std::io::Error) -> CaptureError {
    match e.raw_os_error() {
        Some(13) => CaptureError::Permission(
            "Permission denied opening the capture device. Add your user to the 'video' group: sudo usermod -aG video $USER (then log out and in).".into(),
        ),
        Some(16) => CaptureError::Busy,
        Some(19) | Some(6) | Some(2) => CaptureError::Disconnected,
        _ => CaptureError::Other(e.to_string()),
    }
}

fn read_hex(p: &Path) -> Option<u16> {
    let s = std::fs::read_to_string(p).ok()?;
    u16::from_str_radix(s.trim(), 16).ok()
}

/// VID/PID from sysfs: /sys/class/video4linux/videoN/device is the USB
/// interface; its parent holds idVendor/idProduct.
fn usb_ids(index: usize) -> (Option<u16>, Option<u16>) {
    let dev = Path::new("/sys/class/video4linux")
        .join(format!("video{index}"))
        .join("device");
    let Ok(real) = std::fs::canonicalize(&dev) else {
        return (None, None);
    };
    for dir in real.ancestors().take(4) {
        if let (Some(v), Some(p)) = (
            read_hex(&dir.join("idVendor")),
            read_hex(&dir.join("idProduct")),
        ) {
            return (Some(v), Some(p));
        }
    }
    (None, None)
}

pub fn list_devices() -> Vec<VideoDeviceRef> {
    let mut out = Vec::new();
    for node in v4l::context::enum_devices() {
        let path = node.path().to_string_lossy().to_string();
        let Ok(dev) = Device::with_path(&path) else {
            continue;
        };
        let Ok(caps) = dev.query_caps() else { continue };
        // UVC devices expose a second node for metadata; only keep nodes
        // that can actually capture video.
        let can_capture = dev
            .enum_formats()
            .map(|f| f.iter().any(|d| fourcc_to_format(&d.fourcc).is_some()))
            .unwrap_or(false);
        if !can_capture {
            continue;
        }
        let (vid, pid) = usb_ids(node.index());
        out.push(VideoDeviceRef {
            id: path,
            name: caps.card.clone(),
            vid,
            pid,
            bus: Some(caps.bus.clone()),
        });
    }
    out.sort_by(|a, b| {
        b.capture_likelihood()
            .cmp(&a.capture_likelihood())
            .then(a.id.cmp(&b.id))
    });
    out
}

pub fn list_modes(dev_ref: &VideoDeviceRef) -> Result<Vec<Mode>, CaptureError> {
    let dev = Device::with_path(&dev_ref.id).map_err(map_io)?;
    let mut modes = Vec::new();
    for desc in dev.enum_formats().map_err(map_io)? {
        let Some(format) = fourcc_to_format(&desc.fourcc) else {
            continue;
        };
        let sizes = dev.enum_framesizes(desc.fourcc).map_err(map_io)?;
        for fs in sizes {
            for d in fs.size.to_discrete() {
                let ivals = dev
                    .enum_frameintervals(desc.fourcc, d.width, d.height)
                    .unwrap_or_default();
                let mut any = false;
                for iv in ivals {
                    let fractions: Vec<v4l::Fraction> = match iv.interval {
                        v4l::frameinterval::FrameIntervalEnum::Discrete(f) => vec![f],
                        v4l::frameinterval::FrameIntervalEnum::Stepwise(s) => vec![s.min, s.max],
                    };
                    for f in fractions {
                        if f.numerator > 0 {
                            let fps = (f.denominator as f64 / f.numerator as f64).round() as u32;
                            let m = Mode {
                                width: d.width,
                                height: d.height,
                                fps,
                                format,
                            };
                            if !modes.contains(&m) {
                                modes.push(m);
                            }
                            any = true;
                        }
                    }
                }
                if !any {
                    modes.push(Mode {
                        width: d.width,
                        height: d.height,
                        fps: 0,
                        format,
                    });
                }
            }
        }
    }
    Ok(modes)
}

pub struct V4l2Stream {
    // Field order matters: the stream must be dropped before the device.
    stream: MmapStream<'static>,
    handle: std::sync::Arc<v4l::device::Handle>,
    _dev: Box<Device>,
    mode: Mode,
}

// SAFETY: the stream only references the boxed device it is stored with and
// is only used from the capture thread that owns this struct.
unsafe impl Send for V4l2Stream {}

pub fn open(dev_ref: &VideoDeviceRef, mode: Mode) -> Result<Box<dyn CaptureStream>, CaptureError> {
    let dev = Box::new(Device::with_path(&dev_ref.id).map_err(map_io)?);
    let mut fmt = dev.format().map_err(map_io)?;
    fmt.width = mode.width;
    fmt.height = mode.height;
    fmt.fourcc = format_to_fourcc(mode.format);
    let fmt = dev.set_format(&fmt).map_err(map_io)?;
    let actual_format = fourcc_to_format(&fmt.fourcc).ok_or_else(|| {
        CaptureError::Unsupported(format!("device chose unsupported format {}", fmt.fourcc))
    })?;
    if mode.fps > 0 {
        let params = v4l::video::capture::Parameters::with_fps(mode.fps);
        if let Err(e) = dev.set_params(&params) {
            log::warn!("could not set frame rate {}: {e}", mode.fps);
        }
    }
    let fps = dev
        .params()
        .ok()
        .filter(|p| p.interval.numerator > 0)
        .map(|p| (p.interval.denominator as f64 / p.interval.numerator as f64).round() as u32)
        .unwrap_or(mode.fps);
    let actual = Mode {
        width: fmt.width,
        height: fmt.height,
        fps,
        format: actual_format,
    };
    // SAFETY: `dev` is boxed (stable address) and outlives `stream` because
    // `stream` is declared first in `V4l2Stream` and therefore dropped first.
    let dev_ref_static: &'static Device = unsafe { &*(dev.as_ref() as *const Device) };
    // Few buffers: if the consumer ever falls behind, stale frames queue in
    // the driver, so keep the queue short. We copy out immediately.
    let mut stream =
        MmapStream::with_buffers(dev_ref_static, Type::VideoCapture, 3).map_err(map_io)?;
    // v4l's `next()` re-queues the current buffer before dequeuing, so a
    // timed-out dequeue would make the following call queue a buffer twice
    // (EINVAL). Instead we prime the queue ourselves, start streaming, and
    // only call `next()` once poll() says a frame is ready. Buffer 0 is
    // queued by the first `next()` call.
    for i in 1..8 {
        if V4lCapture::queue(&mut stream, i).is_err() {
            break;
        }
    }
    V4lStream::start(&mut stream).map_err(map_io)?;
    let handle = stream.handle();
    log::info!("V4L2 streaming {} as {actual}", dev_ref.id);
    Ok(Box::new(V4l2Stream {
        stream,
        handle,
        _dev: dev,
        mode: actual,
    }))
}

impl CaptureStream for V4l2Stream {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn next_frame(&mut self, buf: &mut Vec<u8>, timeout: Duration) -> Result<bool, CaptureError> {
        match self.handle.poll(
            libc_pollin(),
            timeout.as_millis().min(i32::MAX as u128) as i32,
        ) {
            Ok(0) => return Ok(false),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Ok(false),
            Err(e) => return Err(map_io(e)),
        }
        match V4lCapture::next(&mut self.stream) {
            Ok((data, meta)) => {
                let used = (meta.bytesused as usize).min(data.len());
                let used = if used == 0 { data.len() } else { used };
                buf.clear();
                buf.extend_from_slice(&data[..used]);
                Ok(true)
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock =>
            {
                Ok(false)
            }
            Err(e) => Err(map_io(e)),
        }
    }
}

const fn libc_pollin() -> i16 {
    0x001 // POLLIN
}
