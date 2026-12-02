//! Native AVFoundation capture backend (macOS).
//!
//! Frames are delivered by an `AVCaptureVideoDataOutput` with
//! `alwaysDiscardsLateVideoFrames` enabled, converted by the system to
//! NV12 ('420v') which the renderer converts to RGB on the GPU. The delegate
//! copies each frame straight into a single "latest frame" slot, so no
//! queue can build up between AVFoundation and the app.
//!
//! macOS decodes MJPEG from UVC devices itself; the delivered format is
//! therefore always NV12 regardless of the device's native format.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use kvm_core::identity::VideoDeviceRef;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceFormat,
    AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession, AVCaptureSessionPresetInputPriority,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    kCVPixelBufferPixelFormatTypeKey, CVPixelBuffer, CVPixelBufferGetBaseAddress,
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferIsPlanar,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};
use parking_lot::{Condvar, Mutex};

use crate::backend::{parse_vid_pid, CaptureError, CaptureStream, Permission};
use crate::frame::{Mode, PixelFormat};

const FOURCC_420V: u32 = u32::from_be_bytes(*b"420v");
const FOURCC_2VUY: u32 = u32::from_be_bytes(*b"2vuy");
const FOURCC_YUVS: u32 = u32::from_be_bytes(*b"yuvs");
const FOURCC_DMB1: u32 = u32::from_be_bytes(*b"dmb1");
const FOURCC_JPEG: u32 = u32::from_be_bytes(*b"jpeg");

fn subtype_format(st: u32) -> PixelFormat {
    match st {
        FOURCC_DMB1 | FOURCC_JPEG => PixelFormat::Mjpeg,
        FOURCC_YUVS => PixelFormat::Yuyv,
        FOURCC_2VUY => PixelFormat::Uyvy,
        _ => PixelFormat::Nv12,
    }
}

pub fn permission() -> Permission {
    let Some(media) = (unsafe { AVMediaTypeVideo }) else {
        return Permission::Denied;
    };
    let st = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) };
    match st {
        AVAuthorizationStatus::Authorized => Permission::Granted,
        AVAuthorizationStatus::NotDetermined => Permission::NotDetermined,
        _ => Permission::Denied,
    }
}

static REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn request_permission() {
    if REQUESTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(media) = (unsafe { AVMediaTypeVideo }) else {
        return;
    };
    let block = block2::RcBlock::new(|granted: Bool| {
        log::info!("camera permission granted: {}", granted.as_bool());
    });
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &block) };
}

#[allow(deprecated)]
fn all_devices() -> Vec<Retained<AVCaptureDevice>> {
    let Some(media) = (unsafe { AVMediaTypeVideo }) else {
        return Vec::new();
    };
    let arr = unsafe { AVCaptureDevice::devicesWithMediaType(media) };
    arr.iter().collect()
}

pub fn list_devices() -> Vec<VideoDeviceRef> {
    autoreleasepool(|_| {
        let mut out: Vec<VideoDeviceRef> = all_devices()
            .iter()
            .map(|d| {
                let id = unsafe { d.uniqueID() }.to_string();
                let name = unsafe { d.localizedName() }.to_string();
                let model = unsafe { d.modelID() }.to_string();
                let (vid, pid) =
                    parse_vid_pid(&model).map_or((None, None), |(v, p)| (Some(v), Some(p)));
                VideoDeviceRef {
                    id,
                    name,
                    vid,
                    pid,
                    bus: None,
                }
            })
            .collect();
        out.sort_by_key(|d| std::cmp::Reverse(d.capture_likelihood()));
        out
    })
}

fn find(dev: &VideoDeviceRef) -> Option<Retained<AVCaptureDevice>> {
    all_devices()
        .into_iter()
        .find(|d| unsafe { d.uniqueID() }.to_string() == dev.id)
}

fn format_info(f: &AVCaptureDeviceFormat) -> (u32, u32, u32, u32) {
    let desc = unsafe { f.formatDescription() };
    let dims = unsafe { CMVideoFormatDescriptionGetDimensions(&desc) };
    let sub = unsafe { desc.media_sub_type() };
    let ranges = unsafe { f.videoSupportedFrameRateRanges() };
    let fps = ranges
        .iter()
        .map(|r| unsafe { r.maxFrameRate() })
        .fold(0.0f64, f64::max);
    (
        dims.width.max(0) as u32,
        dims.height.max(0) as u32,
        fps.round() as u32,
        sub,
    )
}

pub fn list_modes(dev: &VideoDeviceRef) -> Result<Vec<Mode>, CaptureError> {
    autoreleasepool(|_| {
        let d = find(dev).ok_or(CaptureError::NotFound)?;
        let mut modes = Vec::new();
        for f in unsafe { d.formats() }.iter() {
            let (w, h, fps, sub) = format_info(&f);
            let m = Mode {
                width: w,
                height: h,
                fps,
                format: subtype_format(sub),
            };
            if w > 0 && !modes.contains(&m) {
                modes.push(m);
            }
        }
        Ok(modes)
    })
}

/// A delivered frame: tightly packed data, width, height, format.
type DeliveredFrame = (Vec<u8>, u32, u32, PixelFormat);

/// Shared between the delegate (AVFoundation queue) and the stream.
struct Sink {
    slot: Mutex<Option<DeliveredFrame>>,
    cv: Condvar,
    spare: Mutex<Vec<u8>>,
}

impl Sink {
    fn handle(&self, sample: &CMSampleBuffer) {
        let Some(img) = (unsafe { sample.image_buffer() }) else {
            return;
        };
        let pb: &CVPixelBuffer = &img;
        if unsafe { CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) } != 0 {
            return;
        }
        let w = CVPixelBufferGetWidth(pb);
        let h = CVPixelBufferGetHeight(pb);
        let fourcc = CVPixelBufferGetPixelFormatType(pb);
        let mut out = std::mem::take(&mut *self.spare.lock());
        out.clear();
        let format = if CVPixelBufferIsPlanar(pb) {
            // NV12: luma plane then interleaved chroma plane, tightly packed.
            for plane in 0..2usize {
                let base = CVPixelBufferGetBaseAddressOfPlane(pb, plane) as *const u8;
                if base.is_null() {
                    break;
                }
                let bpr = CVPixelBufferGetBytesPerRowOfPlane(pb, plane);
                let rows = CVPixelBufferGetHeightOfPlane(pb, plane);
                let row_bytes = if plane == 0 { w } else { w.div_ceil(2) * 2 };
                for r in 0..rows {
                    // SAFETY: the buffer is locked; each row is `bpr` bytes
                    // and `row_bytes <= bpr`.
                    let row = unsafe {
                        std::slice::from_raw_parts(base.add(r * bpr), row_bytes.min(bpr))
                    };
                    out.extend_from_slice(row);
                }
            }
            PixelFormat::Nv12
        } else {
            let base = CVPixelBufferGetBaseAddress(pb) as *const u8;
            let bpr = CVPixelBufferGetBytesPerRow(pb);
            if !base.is_null() {
                for r in 0..h {
                    // SAFETY: as above.
                    let row =
                        unsafe { std::slice::from_raw_parts(base.add(r * bpr), (w * 2).min(bpr)) };
                    out.extend_from_slice(row);
                }
            }
            if fourcc == FOURCC_YUVS {
                PixelFormat::Yuyv
            } else {
                PixelFormat::Uyvy
            }
        };
        unsafe { CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
        if let Some((old, ..)) = self.slot.lock().replace((out, w as u32, h as u32, format)) {
            *self.spare.lock() = old;
        }
        self.cv.notify_one();
    }
}

struct Ivars {
    sink: Arc<Sink>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "TetherKVMCaptureDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _conn: &AVCaptureConnection,
        ) {
            self.ivars().sink.handle(sample);
        }
    }
);

impl Delegate {
    fn new(sink: Arc<Sink>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { sink });
        unsafe { msg_send![super(this), init] }
    }
}

pub struct AvfStream {
    session: Retained<AVCaptureSession>,
    _output: Retained<AVCaptureVideoDataOutput>,
    _delegate: Retained<Delegate>,
    _queue: dispatch2::DispatchRetained<dispatch2::DispatchQueue>,
    sink: Arc<Sink>,
    mode: Mode,
}

// SAFETY: the Objective-C objects are created on the capture thread and only
// used from it (AVFoundation itself is thread-safe for these calls); frames
// cross threads through the `Sink` mutex.
unsafe impl Send for AvfStream {}

fn ns_error(e: &objc2_foundation::NSError) -> CaptureError {
    let msg = e.localizedDescription().to_string();
    if msg.to_ascii_lowercase().contains("not authorized") || e.code() == -11852 {
        CaptureError::Permission(
            "Camera access was denied. Allow it in System Settings › Privacy & Security › Camera."
                .into(),
        )
    } else {
        CaptureError::Other(msg)
    }
}

pub fn open(dev: &VideoDeviceRef, mode: Mode) -> Result<Box<dyn CaptureStream>, CaptureError> {
    autoreleasepool(|_| {
        let device = find(dev).ok_or(CaptureError::NotFound)?;
        // Pick the device format matching the requested mode.
        let formats: Vec<Retained<AVCaptureDeviceFormat>> =
            unsafe { device.formats() }.iter().collect();
        let chosen = formats
            .iter()
            .filter(|f| {
                let (w, h, fps, sub) = format_info(f);
                w == mode.width
                    && h == mode.height
                    && fps >= mode.fps
                    && subtype_format(sub) == mode.format
            })
            .min_by_key(|f| format_info(f).2)
            .or_else(|| {
                formats.iter().find(|f| {
                    let (w, h, ..) = format_info(f);
                    w == mode.width && h == mode.height
                })
            })
            .cloned();

        // AVFoundation reports invalid configurations by raising
        // Objective-C exceptions, which would abort the process. Catch them
        // and retry with progressively less specific configurations: some
        // UVC cards (e.g. MS2109) reject explicit frame-rate control.
        let attempts: [(Option<&Retained<AVCaptureDeviceFormat>>, bool); 3] = [
            (chosen.as_ref(), true),
            (chosen.as_ref(), false),
            (None, false),
        ];
        let mut last_err = CaptureError::Other("no configuration attempted".into());
        let mut opened = None;
        for (format, set_rate) in attempts {
            if format.is_none() && chosen.is_none() && set_rate {
                continue;
            }
            match try_configure(&device, format, if set_rate { mode.fps } else { 0 }) {
                Ok(parts) => {
                    opened = Some((parts, format.is_some()));
                    break;
                }
                Err(e) => {
                    log::warn!(
                        "AVFoundation configuration (format: {}, rate: {set_rate}) failed: {e}",
                        format.is_some()
                    );
                    last_err = e;
                    if matches!(last_err, CaptureError::Busy | CaptureError::Permission(_)) {
                        break;
                    }
                }
            }
        }
        let Some(((session, output, delegate, queue, sink), used_format)) = opened else {
            return Err(last_err);
        };
        let chosen = if used_format { chosen } else { None };
        let (w, h, fps) = chosen
            .as_ref()
            .map(|f| {
                let (w, h, fps, _) = format_info(f);
                (w, h, fps.min(mode.fps.max(1)))
            })
            .unwrap_or((mode.width, mode.height, mode.fps));
        log::info!("AVFoundation streaming {} at {w}x{h}@{fps}", dev.name);
        let _ = &session;
        Ok(Box::new(AvfStream {
            session,
            _output: output,
            _delegate: delegate,
            _queue: queue,
            sink,
            mode: Mode {
                width: w,
                height: h,
                fps,
                format: PixelFormat::Nv12,
            },
        }) as Box<dyn CaptureStream>)
    })
}

type Parts = (
    Retained<AVCaptureSession>,
    Retained<AVCaptureVideoDataOutput>,
    Retained<Delegate>,
    dispatch2::DispatchRetained<dispatch2::DispatchQueue>,
    Arc<Sink>,
);

fn exception_text(e: Option<Retained<objc2::exception::Exception>>) -> String {
    e.map(|e| format!("{e:?}"))
        .unwrap_or_else(|| "unknown exception".into())
}

/// Build and start a capture session. Objective-C exceptions are caught and
/// returned as errors. The device format is configured *before* any session
/// exists, so an exception there cannot leave a half-built session (and its
/// device input) behind.
fn try_configure(
    device: &AVCaptureDevice,
    format: Option<&Retained<AVCaptureDeviceFormat>>,
    fps: u32,
) -> Result<Parts, CaptureError> {
    if let Some(f) = format {
        if unsafe { device.lockForConfiguration() }.is_err() {
            return Err(CaptureError::Busy);
        }
        let r = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
            device.setActiveFormat(f);
            // Only cap the rate (minimum frame duration); forcing an exact
            // rate is rejected by more devices.
            let want = fps as f64;
            let supported = fps > 0
                && f.videoSupportedFrameRateRanges()
                    .iter()
                    .any(|r| r.minFrameRate() - 0.5 <= want && want <= r.maxFrameRate() + 0.5);
            if supported {
                device.setActiveVideoMinFrameDuration(CMTime::new(1, fps as i32));
            }
        }));
        let _ = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
            device.unlockForConfiguration()
        }));
        if let Err(e) = r {
            return Err(CaptureError::Other(format!(
                "the capture device rejected the format ({})",
                exception_text(e)
            )));
        }
    }
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(device) }
        .map_err(|e| ns_error(&e))?;
    let keep_format = format.is_some();
    let result = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
        let session = AVCaptureSession::new();
        let output = AVCaptureVideoDataOutput::new();
        output.setAlwaysDiscardsLateVideoFrames(true);
        let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let value = NSNumber::new_u32(FOURCC_420V);
        let value: &AnyObject = &value;
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
        output.setVideoSettings(Some(&settings));
        let sink = Arc::new(Sink {
            slot: Mutex::new(None),
            cv: Condvar::new(),
            spare: Mutex::new(Vec::new()),
        });
        let delegate = Delegate::new(sink.clone());
        let queue =
            dispatch2::DispatchQueue::new("io.github.palermostest25.tetherkvm.capture", None);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        session.beginConfiguration();
        if keep_format && session.canSetSessionPreset(AVCaptureSessionPresetInputPriority) {
            // Keep the device format chosen above instead of a preset's.
            session.setSessionPreset(AVCaptureSessionPresetInputPriority);
        }
        if !session.canAddInput(&input) {
            session.commitConfiguration();
            return Err(CaptureError::Busy);
        }
        session.addInput(&input);
        if !session.canAddOutput(&output) {
            session.commitConfiguration();
            return Err(CaptureError::Other("cannot add video output".into()));
        }
        session.addOutput(&output);
        session.commitConfiguration();
        session.startRunning();
        Ok((session, output, delegate, queue, sink))
    }));
    match result {
        Ok(r) => r,
        Err(e) => Err(CaptureError::Other(format!(
            "the capture device rejected the configuration ({})",
            exception_text(e)
        ))),
    }
}

impl CaptureStream for AvfStream {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn next_frame(&mut self, buf: &mut Vec<u8>, timeout: Duration) -> Result<bool, CaptureError> {
        let mut g = self.sink.slot.lock();
        if g.is_none() {
            self.sink.cv.wait_for(&mut g, timeout);
        }
        let Some((data, w, h, format)) = g.take() else {
            drop(g);
            if !unsafe { self.session.isRunning() } {
                return Err(CaptureError::Disconnected);
            }
            return Ok(false);
        };
        drop(g);
        // The system may scale; report what is actually delivered.
        self.mode.width = w;
        self.mode.height = h;
        self.mode.format = format;
        let old = std::mem::replace(buf, data);
        *self.sink.spare.lock() = old;
        Ok(true)
    }
}

impl Drop for AvfStream {
    fn drop(&mut self) {
        autoreleasepool(|_| unsafe {
            self.session.stopRunning();
            self._output.setSampleBufferDelegate_queue(None, None);
        });
    }
}
