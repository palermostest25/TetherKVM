//! Windows capture through Media Foundation (via the `nokhwa` bindings).
//!
//! All calls happen on the capture thread: nokhwa initialises COM/MF once
//! per process from the first calling thread.
//!
//! Devices are identified by their Media Foundation symbolic link, which is
//! stable per physical device and USB port and embeds the USB VID/PID.

use std::time::Duration;

use kvm_core::identity::VideoDeviceRef;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
};
use nokhwa::{Camera, NokhwaError};

use crate::backend::{parse_vid_pid, CaptureError, CaptureStream};
use crate::frame::{Mode, PixelFormat};

fn map_err(e: NokhwaError) -> CaptureError {
    let s = e.to_string();
    let l = s.to_ascii_lowercase();
    if l.contains("access") && l.contains("denied") {
        CaptureError::Permission(
            "Windows blocked camera access. Enable Settings › Privacy & security › Camera › 'Let desktop apps access your camera'.".into(),
        )
    } else if l.contains("in use") || l.contains("busy") || l.contains("0xc00d3704") {
        CaptureError::Busy
    } else {
        CaptureError::Other(s)
    }
}

fn to_format(f: FrameFormat) -> Option<PixelFormat> {
    Some(match f {
        FrameFormat::MJPEG => PixelFormat::Mjpeg,
        FrameFormat::YUYV => PixelFormat::Yuyv,
        FrameFormat::NV12 => PixelFormat::Nv12,
        FrameFormat::RAWRGB => PixelFormat::Rgb24,
        FrameFormat::GRAY | FrameFormat::RAWBGR => return None,
    })
}

fn from_format(f: PixelFormat) -> FrameFormat {
    match f {
        PixelFormat::Mjpeg => FrameFormat::MJPEG,
        PixelFormat::Yuyv | PixelFormat::Uyvy => FrameFormat::YUYV,
        PixelFormat::Nv12 => FrameFormat::NV12,
        PixelFormat::Rgb24 | PixelFormat::Bgra => FrameFormat::RAWRGB,
    }
}

pub fn list_devices() -> Vec<VideoDeviceRef> {
    let infos = match nokhwa::query(ApiBackend::MediaFoundation) {
        Ok(i) => i,
        Err(e) => {
            log::warn!("Media Foundation enumeration failed: {e}");
            return Vec::new();
        }
    };
    let mut out: Vec<VideoDeviceRef> = infos
        .into_iter()
        .map(|i| {
            let link = i.misc();
            let (vid, pid) = parse_vid_pid(&link).map_or((None, None), |(v, p)| (Some(v), Some(p)));
            VideoDeviceRef {
                id: link,
                name: i.human_name(),
                vid,
                pid,
                bus: None,
            }
        })
        .collect();
    out.sort_by(|a, b| b.capture_likelihood().cmp(&a.capture_likelihood()));
    out
}

fn find_index(dev: &VideoDeviceRef) -> Result<CameraIndex, CaptureError> {
    let infos = nokhwa::query(ApiBackend::MediaFoundation).map_err(map_err)?;
    infos
        .iter()
        .find(|i| i.misc() == dev.id)
        .or_else(|| infos.iter().find(|i| i.human_name() == dev.name))
        .map(|i| i.index().clone())
        .ok_or(CaptureError::NotFound)
}

fn camera(index: CameraIndex, req: RequestedFormatType) -> Result<Camera, CaptureError> {
    Camera::with_backend(
        index,
        RequestedFormat::new::<RgbFormat>(req),
        ApiBackend::MediaFoundation,
    )
    .map_err(map_err)
}

pub fn list_modes(dev: &VideoDeviceRef) -> Result<Vec<Mode>, CaptureError> {
    let idx = find_index(dev)?;
    let mut cam = camera(idx, RequestedFormatType::None)?;
    let formats = cam.compatible_camera_formats().map_err(map_err)?;
    let mut modes: Vec<Mode> = formats
        .into_iter()
        .filter_map(|f| {
            Some(Mode {
                width: f.width(),
                height: f.height(),
                fps: f.frame_rate(),
                format: to_format(f.format())?,
            })
        })
        .collect();
    modes.dedup();
    Ok(modes)
}

pub struct MsmfStream {
    cam: Camera,
    mode: Mode,
}

// SAFETY: the camera is created and used exclusively on the capture thread
// that owns this stream.
unsafe impl Send for MsmfStream {}

pub fn open(dev: &VideoDeviceRef, mode: Mode) -> Result<Box<dyn CaptureStream>, CaptureError> {
    let idx = find_index(dev)?;
    let fmt = CameraFormat::new_from(mode.width, mode.height, from_format(mode.format), mode.fps);
    let mut cam = camera(idx, RequestedFormatType::Exact(fmt))?;
    cam.open_stream().map_err(map_err)?;
    let actual = cam.camera_format();
    let mode = Mode {
        width: actual.width(),
        height: actual.height(),
        fps: actual.frame_rate(),
        format: to_format(actual.format()).unwrap_or(mode.format),
    };
    Ok(Box::new(MsmfStream { cam, mode }))
}

impl CaptureStream for MsmfStream {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn next_frame(&mut self, buf: &mut Vec<u8>, _timeout: Duration) -> Result<bool, CaptureError> {
        // ReadSample is synchronous; the source reader keeps only a small
        // internal queue so this returns the next frame as it arrives.
        let data = self.cam.frame_raw().map_err(|e| {
            let s = e.to_string();
            if s.to_ascii_lowercase().contains("device") && s.to_ascii_lowercase().contains("remov")
            {
                CaptureError::Disconnected
            } else {
                CaptureError::Other(s)
            }
        })?;
        buf.clear();
        buf.extend_from_slice(&data);
        Ok(true)
    }
}

impl Drop for MsmfStream {
    fn drop(&mut self) {
        let _ = self.cam.stop_stream();
    }
}
