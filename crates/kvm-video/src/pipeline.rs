//! The capture pipeline: device discovery, hot-plug recovery, capture,
//! decoding and frame hand-off to the renderer.
//!
//! ```text
//! capture thread ──(latest-wins slot)──> decode thread ──(latest-wins slot)──> renderer
//!        └──────────────(raw formats skip decoding)─────────────────────────┘
//! ```
//!
//! Every hand-off holds at most one frame: if a consumer is slower than the
//! producer the older frame is dropped, never queued, so latency can not
//! accumulate.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use kvm_core::identity::{best_video_match, VideoDeviceRef};
use parking_lot::{Condvar, Mutex};

use crate::backend::{self, CaptureError, CaptureStream, MOCK_ID};
use crate::frame::{GpuFormat, Mode, PixelFormat, VideoFrame};
use crate::mock::SceneFn;
use crate::record::Recording;
use crate::select::{select_mode, ModeRequest};

#[derive(Debug, Clone)]
pub struct VideoRequest {
    /// Preferred device; `None` auto-selects a capture card.
    pub device: Option<VideoDeviceRef>,
    /// The user explicitly picked this device (open even if it looks like a
    /// webcam).
    pub explicit: bool,
    pub mode: ModeRequest,
    pub detect_no_signal: bool,
}

impl Default for VideoRequest {
    fn default() -> Self {
        Self {
            device: None,
            explicit: false,
            mode: ModeRequest::default(),
            detect_no_signal: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VideoState {
    #[default]
    Searching,
    Opening(String),
    Streaming,
    /// Streaming, but the card shows its "no signal" pattern.
    NoSignal,
    /// Device open but no frames arriving.
    Stalled,
    /// Stopped by the user.
    Stopped,
    PermissionNeeded(String),
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct VideoStats {
    pub frames: u64,
    pub capture_fps: f32,
    pub decode_ms: f32,
    /// Frames replaced before the renderer took them.
    pub dropped: u64,
    pub decode_errors: u64,
    pub last_frame: Option<Instant>,
    pub frame_size: (u32, u32),
    pub bytes_per_frame: usize,
}

#[derive(Debug, Clone, Default)]
pub struct RecordingInfo {
    pub files: Vec<PathBuf>,
    pub seconds: f64,
    pub bytes: u64,
    pub frames: u64,
}

#[derive(Debug, Clone, Default)]
pub struct VideoStatus {
    pub state: VideoState,
    pub device: Option<VideoDeviceRef>,
    pub devices: Vec<VideoDeviceRef>,
    pub modes: Vec<Mode>,
    pub mode: Option<Mode>,
    pub stats: VideoStats,
    pub recording: Option<RecordingInfo>,
    pub notice: Option<String>,
    /// Increments on every (re)open.
    pub open_serial: u64,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

enum Ctl {
    Request(VideoRequest),
    Stop,
    Rescan,
    StartRecording(PathBuf),
    StopRecording,
    Shutdown,
}

struct Slot<T> {
    v: Mutex<Option<T>>,
    cv: Condvar,
}

impl<T> Slot<T> {
    fn new() -> Self {
        Self {
            v: Mutex::new(None),
            cv: Condvar::new(),
        }
    }
    /// Replace the content; returns true if an unconsumed value was dropped.
    fn put(&self, t: T) -> Option<T> {
        let old = self.v.lock().replace(t);
        self.cv.notify_one();
        old
    }
    fn take(&self) -> Option<T> {
        self.v.lock().take()
    }
    fn wait_take(&self, timeout: Duration) -> Option<T> {
        let mut g = self.v.lock();
        if g.is_none() {
            self.cv.wait_for(&mut g, timeout);
        }
        g.take()
    }
}

struct Compressed {
    data: Vec<u8>,
    at: Instant,
    seq: u64,
}

struct Shared {
    out: Slot<VideoFrame>,
    jpeg_in: Slot<Compressed>,
    /// Recycled buffers to avoid per-frame allocation.
    pool: Mutex<Vec<Vec<u8>>>,
    status: Mutex<VideoStatus>,
    notify: Notify,
    alive: std::sync::atomic::AtomicBool,
    recording: Mutex<Option<RecorderHandle>>,
}

impl Shared {
    fn buffer(&self) -> Vec<u8> {
        self.pool.lock().pop().unwrap_or_default()
    }
    fn recycle(&self, mut b: Vec<u8>) {
        let mut p = self.pool.lock();
        if p.len() < 3 {
            b.clear();
            p.push(b);
        }
    }
    fn publish(&self, f: VideoFrame) {
        if let Some(old) = self.out.put(f) {
            self.status.lock().stats.dropped += 1;
            self.recycle(old.data);
        }
        (self.notify)();
    }
    fn set_status(&self, f: impl FnOnce(&mut VideoStatus)) {
        f(&mut self.status.lock());
        (self.notify)();
    }
}

/// Recorder runs on its own thread so encoding never stalls capture.
struct RecorderHandle {
    tx: Sender<RecMsg>,
    thread: Option<JoinHandle<()>>,
}

enum RecMsg {
    Jpeg(Vec<u8>, Instant, u32, u32),
    Raw(VideoFrame),
    Stop,
}

pub struct VideoService {
    tx: Sender<Ctl>,
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl VideoService {
    pub fn spawn(req: VideoRequest, mock_scene: Option<SceneFn>, notify: Notify) -> Self {
        let shared = Arc::new(Shared {
            out: Slot::new(),
            jpeg_in: Slot::new(),
            pool: Mutex::new(Vec::new()),
            status: Mutex::new(VideoStatus::default()),
            notify,
            alive: std::sync::atomic::AtomicBool::new(true),
            recording: Mutex::new(None),
        });
        let (tx, rx) = crossbeam_channel::unbounded();
        let s1 = shared.clone();
        let cap = std::thread::Builder::new()
            .name("video-capture".into())
            .spawn(move || CaptureLoop::new(s1, rx, req, mock_scene).run())
            .expect("spawn capture thread");
        let s2 = shared.clone();
        let dec = std::thread::Builder::new()
            .name("video-decode".into())
            .spawn(move || decode_loop(s2))
            .expect("spawn decode thread");
        Self {
            tx,
            shared,
            threads: vec![cap, dec],
        }
    }

    /// Take the newest frame, if a new one arrived since the last call.
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.shared.out.take()
    }

    /// Return a frame's buffer for reuse after uploading it.
    pub fn recycle(&self, f: VideoFrame) {
        self.shared.recycle(f.data);
    }

    pub fn status(&self) -> VideoStatus {
        self.shared.status.lock().clone()
    }

    pub fn take_notice(&self) -> Option<String> {
        self.shared.status.lock().notice.take()
    }

    pub fn request(&self, r: VideoRequest) {
        let _ = self.tx.send(Ctl::Request(r));
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Ctl::Stop);
    }
    pub fn rescan(&self) {
        let _ = self.tx.send(Ctl::Rescan);
    }
    pub fn start_recording(&self, path: PathBuf) {
        let _ = self.tx.send(Ctl::StartRecording(path));
    }
    pub fn stop_recording(&self) {
        let _ = self.tx.send(Ctl::StopRecording);
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(Ctl::Shutdown);
        self.shared
            .alive
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.shared.jpeg_in.cv.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        stop_recorder(&self.shared);
    }
}

impl Drop for VideoService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn stop_recorder(shared: &Arc<Shared>) {
    let rec = shared.recording.lock().take();
    if let Some(mut r) = rec {
        let _ = r.tx.send(RecMsg::Stop);
        if let Some(t) = r.thread.take() {
            let _ = t.join();
        }
    }
}

fn decode_loop(shared: Arc<Shared>) {
    let mut avg_ms = 0.0f32;
    while shared.alive.load(std::sync::atomic::Ordering::SeqCst) {
        let Some(c) = shared.jpeg_in.wait_take(Duration::from_millis(100)) else {
            continue;
        };
        let t = Instant::now();
        let mut out = shared.buffer();
        match crate::decode::decode_rgba(&c.data, &mut out) {
            Ok((w, h)) => {
                let ms = t.elapsed().as_secs_f32() * 1000.0;
                avg_ms = if avg_ms == 0.0 {
                    ms
                } else {
                    avg_ms * 0.9 + ms * 0.1
                };
                shared.status.lock().stats.decode_ms = avg_ms;
                shared.publish(VideoFrame {
                    format: GpuFormat::Rgba,
                    width: w,
                    height: h,
                    data: out,
                    seq: c.seq,
                    captured_at: c.at,
                    bt709: false,
                });
            }
            Err(e) => {
                // Truncated/corrupt frames happen on USB bandwidth trouble;
                // skip them.
                log::debug!("{e}");
                shared.status.lock().stats.decode_errors += 1;
                shared.recycle(out);
            }
        }
        shared.recycle(c.data);
    }
}

struct CaptureLoop {
    shared: Arc<Shared>,
    rx: Receiver<Ctl>,
    req: VideoRequest,
    mock: Option<SceneFn>,
    stream: Option<Box<dyn CaptureStream>>,
    stopped: bool,
    next_scan: Instant,
    backoff: Duration,
    seq: u64,
    last_frame: Instant,
    fps_window: (Instant, u32),
    nosignal_check: Instant,
    /// Devices that reported "busy" (used by another app or session), and
    /// until when automatic selection skips them.
    busy: std::collections::HashMap<String, Instant>,
    shutdown: bool,
}

impl CaptureLoop {
    fn new(
        shared: Arc<Shared>,
        rx: Receiver<Ctl>,
        req: VideoRequest,
        mock: Option<SceneFn>,
    ) -> Self {
        Self {
            shared,
            rx,
            req,
            mock,
            stream: None,
            stopped: false,
            next_scan: Instant::now(),
            backoff: Duration::from_millis(500),
            seq: 0,
            last_frame: Instant::now(),
            fps_window: (Instant::now(), 0),
            nosignal_check: Instant::now(),
            busy: std::collections::HashMap::new(),
            shutdown: false,
        }
    }

    fn devices(&self) -> Vec<VideoDeviceRef> {
        let mut d = backend::list_devices();
        if self.mock.is_some() {
            d.insert(0, backend::mock_device());
        }
        d
    }

    fn run(mut self) {
        while !self.shutdown {
            self.handle_controls();
            if self.shutdown {
                break;
            }
            if self.stream.is_some() {
                self.capture_one();
            } else {
                self.discover();
            }
        }
        self.stream = None;
    }

    fn handle_controls(&mut self) {
        loop {
            let msg = match self.rx.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.shutdown = true;
                    return;
                }
            };
            match msg {
                Ctl::Shutdown => self.shutdown = true,
                Ctl::Request(r) => {
                    self.req = r;
                    self.stopped = false;
                    self.close("settings changed");
                    self.next_scan = Instant::now();
                }
                Ctl::Stop => {
                    self.close("stopped");
                    self.stopped = true;
                    self.shared.set_status(|s| s.state = VideoState::Stopped);
                }
                Ctl::Rescan => {
                    self.stopped = false;
                    self.next_scan = Instant::now();
                    self.backoff = Duration::from_millis(500);
                }
                Ctl::StartRecording(path) => self.start_recording(path),
                Ctl::StopRecording => {
                    let files = self
                        .shared
                        .status
                        .lock()
                        .recording
                        .as_ref()
                        .map(|r| r.files.clone())
                        .unwrap_or_default();
                    stop_recorder(&self.shared);
                    self.shared.set_status(|s| {
                        s.recording = None;
                        if let Some(f) = files.first() {
                            s.notice = Some(format!("Recording saved to {}", f.display()));
                        }
                    });
                }
            }
        }
    }

    fn close(&mut self, why: &str) {
        if self.stream.take().is_some() {
            log::info!("video closed: {why}");
        }
    }

    fn discover(&mut self) {
        if self.stopped || Instant::now() < self.next_scan {
            std::thread::sleep(Duration::from_millis(50));
            return;
        }
        self.next_scan = Instant::now() + Duration::from_secs(2);
        let devices = self.devices();
        let now = Instant::now();
        self.busy.retain(|_, until| *until > now);
        if self.shared.status.lock().devices != devices {
            let d2 = devices.clone();
            self.shared.set_status(|s| s.devices = d2);
        }
        let pick = match &self.req.device {
            Some(pref) => best_video_match(pref, &devices).cloned().or_else(|| {
                // Preferred device absent: fall back to an obvious capture
                // card unless the user insisted on a specific one.
                if self.req.explicit {
                    None
                } else {
                    devices
                        .iter()
                        .find(|d| d.capture_likelihood() >= 60 && !self.busy.contains_key(&d.id))
                        .cloned()
                }
            }),
            // Skip cards another session is using, so a second window picks
            // the second capture card.
            None => devices
                .iter()
                .find(|d| d.capture_likelihood() >= 60 && !self.busy.contains_key(&d.id))
                .cloned(),
        };
        let Some(dev) = pick else {
            let msg_state = VideoState::Searching;
            self.shared.set_status(|s| {
                s.state = msg_state;
                s.device = None;
                s.mode = None;
            });
            return;
        };
        if dev.id != MOCK_ID && backend::camera_permission() != backend::Permission::Granted {
            backend::request_camera_permission();
            self.shared.set_status(|s| {
                s.state = VideoState::PermissionNeeded(
                    "Camera access is required to show the capture card. Allow it in System Settings › Privacy & Security › Camera, then reopen the app.".into(),
                )
            });
            return;
        }
        self.open(dev);
    }

    fn open(&mut self, dev: VideoDeviceRef) {
        self.shared.set_status(|s| {
            s.state = VideoState::Opening(dev.name.clone());
            s.device = Some(dev.clone());
        });
        let modes = if dev.id == MOCK_ID {
            Ok(crate::mock::modes())
        } else {
            backend::list_modes(&dev)
        };
        let result = modes.and_then(|modes| {
            let mode = select_mode(&modes, &self.req.mode).ok_or_else(|| {
                CaptureError::Unsupported("the device offers no supported video format".into())
            })?;
            let m2 = modes.clone();
            self.shared.set_status(|s| s.modes = m2);
            log::info!("opening {} ({}) as {mode}", dev.name, dev.id);
            if dev.id == MOCK_ID {
                crate::mock::open(mode, self.mock.clone().expect("mock scene"))
            } else {
                backend::open(&dev, mode)
            }
        });
        match result {
            Ok(stream) => {
                let mode = stream.mode();
                self.stream = Some(stream);
                self.backoff = Duration::from_millis(500);
                self.last_frame = Instant::now();
                self.fps_window = (Instant::now(), 0);
                self.shared.set_status(|s| {
                    s.state = VideoState::Streaming;
                    s.mode = Some(mode);
                    s.open_serial += 1;
                    s.stats.capture_fps = 0.0;
                });
            }
            Err(e) => {
                log::warn!("cannot open {}: {e}", dev.name);
                if matches!(e, CaptureError::Busy) {
                    self.busy
                        .insert(dev.id.clone(), Instant::now() + Duration::from_secs(15));
                }
                let state = match &e {
                    CaptureError::Permission(m) => VideoState::PermissionNeeded(m.clone()),
                    CaptureError::Busy => VideoState::Error(format!(
                        "{} is in use by another application or session.",
                        dev.name
                    )),
                    other => VideoState::Error(format!("Cannot open {}: {other}", dev.name)),
                };
                self.shared.set_status(|s| s.state = state);
                self.next_scan = Instant::now() + self.backoff;
                self.backoff = (self.backoff * 2).min(Duration::from_secs(5));
            }
        }
    }

    fn capture_one(&mut self) {
        let mut buf = self.shared.buffer();
        let stream = self.stream.as_mut().expect("stream");
        let result = stream.next_frame(&mut buf, Duration::from_millis(100));
        // Read the mode after the frame: some backends report the size of
        // the frame actually delivered.
        let mode = stream.mode();
        match result {
            Ok(true) => {
                self.last_frame = Instant::now();
                self.on_frame(mode, buf);
            }
            Ok(false) => {
                self.shared.recycle(buf);
                let since = self.last_frame.elapsed();
                if since > Duration::from_secs(3) {
                    // Stalled device (e.g. the source changed resolution and
                    // the card stopped streaming): reopen it.
                    log::warn!("no frames for {since:?}, reopening");
                    self.close("stalled");
                    self.shared.set_status(|s| s.state = VideoState::Stalled);
                    self.next_scan = Instant::now();
                } else if since > Duration::from_millis(1500) {
                    let st = self.shared.status.lock().state.clone();
                    if st == VideoState::Streaming {
                        self.shared.set_status(|s| s.state = VideoState::Stalled);
                    }
                }
            }
            Err(e) => {
                self.shared.recycle(buf);
                log::warn!("capture error: {e}");
                self.close("error");
                let msg = match e {
                    CaptureError::Disconnected => "Capture device disconnected.".to_string(),
                    other => format!("Capture error: {other}"),
                };
                self.shared.set_status(|s| {
                    s.state = VideoState::Error(msg);
                    s.mode = None;
                });
                self.next_scan = Instant::now() + Duration::from_millis(700);
            }
        }
    }

    fn on_frame(&mut self, mode: Mode, buf: Vec<u8>) {
        self.seq += 1;
        let now = Instant::now();
        // Statistics.
        self.fps_window.1 += 1;
        let win = now.duration_since(self.fps_window.0);
        if win >= Duration::from_secs(1) {
            let fps = self.fps_window.1 as f32 / win.as_secs_f32();
            self.fps_window = (now, 0);
            let len = buf.len();
            self.shared.set_status(|s| {
                s.stats.capture_fps = fps;
                s.stats.bytes_per_frame = len;
            });
        }
        {
            let mut st = self.shared.status.lock();
            st.stats.frames += 1;
            st.stats.last_frame = Some(now);
            st.stats.frame_size = (mode.width, mode.height);
            if st.state == VideoState::Stalled {
                st.state = VideoState::Streaming;
            }
        }
        // Recording hook (MJPEG is passed through untouched).
        if let Some(r) = self.shared.recording.lock().as_ref() {
            if mode.format == PixelFormat::Mjpeg {
                let _ =
                    r.tx.try_send(RecMsg::Jpeg(buf.clone(), now, mode.width, mode.height));
            }
        }
        let gpu = match mode.format {
            PixelFormat::Mjpeg => {
                let c = Compressed {
                    data: buf,
                    at: now,
                    seq: self.seq,
                };
                if let Some(old) = self.shared.jpeg_in.put(c) {
                    self.shared.status.lock().stats.dropped += 1;
                    self.shared.recycle(old.data);
                }
                return self.check_no_signal_later();
            }
            PixelFormat::Yuyv => GpuFormat::Yuyv,
            PixelFormat::Uyvy => GpuFormat::Uyvy,
            PixelFormat::Nv12 => GpuFormat::Nv12,
            PixelFormat::Rgb24 | PixelFormat::Bgra => {
                // Rare; convert to RGBA on the CPU.
                let mut out = self.shared.buffer();
                out.clear();
                let bgr = mode.format == PixelFormat::Bgra;
                let step = if bgr { 4 } else { 3 };
                for px in buf.chunks_exact(step) {
                    if bgr {
                        out.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    } else {
                        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                }
                self.shared.recycle(buf);
                self.publish_raw(GpuFormat::Rgba, mode, out, now);
                return;
            }
        };
        let expected = mode.format.frame_size(mode.width, mode.height).unwrap_or(0);
        if buf.len() < expected {
            // Short frame (USB hiccup or a mode change): skip it.
            self.shared.status.lock().stats.decode_errors += 1;
            self.shared.recycle(buf);
            return;
        }
        self.publish_raw(gpu, mode, buf, now);
    }

    fn publish_raw(&mut self, format: GpuFormat, mode: Mode, data: Vec<u8>, at: Instant) {
        let frame = VideoFrame {
            format,
            width: mode.width,
            height: mode.height,
            data,
            seq: self.seq,
            captured_at: at,
            bt709: mode.height >= 720,
        };
        if let Some(r) = self.shared.recording.lock().as_ref() {
            if !r.tx.is_full() {
                let copy = VideoFrame {
                    data: frame.data.clone(),
                    ..frame_meta(&frame)
                };
                let _ = r.tx.try_send(RecMsg::Raw(copy));
            }
        }
        if self.req.detect_no_signal && self.nosignal_check.elapsed() > Duration::from_millis(1000)
        {
            self.nosignal_check = Instant::now();
            self.update_no_signal(crate::nosignal::is_no_signal_pattern(&frame));
        }
        self.shared.publish(frame);
    }

    /// For MJPEG the check runs on the renderer's copy via `check_frame`.
    fn check_no_signal_later(&mut self) {
        if self.req.detect_no_signal && self.nosignal_check.elapsed() > Duration::from_millis(1000)
        {
            self.nosignal_check = Instant::now();
            let ns = {
                let g = self.shared.out.v.lock();
                g.as_ref().map(crate::nosignal::is_no_signal_pattern)
            };
            if let Some(ns) = ns {
                self.update_no_signal(ns);
            }
        }
    }

    fn update_no_signal(&self, no_signal: bool) {
        let state = self.shared.status.lock().state.clone();
        match (no_signal, state) {
            (true, VideoState::Streaming) => {
                self.shared.set_status(|s| s.state = VideoState::NoSignal)
            }
            (false, VideoState::NoSignal) => {
                self.shared.set_status(|s| s.state = VideoState::Streaming)
            }
            _ => {}
        }
    }

    fn start_recording(&mut self, path: PathBuf) {
        stop_recorder(&self.shared);
        let Some(mode) = self.stream.as_ref().map(|s| s.mode()) else {
            self.shared
                .set_status(|s| s.notice = Some("No video to record.".into()));
            return;
        };
        let (w, h) = (mode.width, mode.height);
        let rec = match Recording::start(path, w, h, mode.fps) {
            Ok(r) => r,
            Err(e) => {
                self.shared
                    .set_status(|s| s.notice = Some(format!("Cannot start recording: {e}")));
                return;
            }
        };
        let (tx, rx) = crossbeam_channel::bounded::<RecMsg>(4);
        let shared = self.shared.clone();
        let thread = std::thread::Builder::new()
            .name("video-record".into())
            .spawn(move || recorder_loop(rec, rx, shared))
            .expect("spawn recorder");
        *self.shared.recording.lock() = Some(RecorderHandle {
            tx,
            thread: Some(thread),
        });
        self.shared
            .set_status(|s| s.recording = Some(RecordingInfo::default()));
    }
}

fn frame_meta(f: &VideoFrame) -> VideoFrame {
    VideoFrame {
        format: f.format,
        width: f.width,
        height: f.height,
        data: Vec::new(),
        seq: f.seq,
        captured_at: f.captured_at,
        bt709: f.bt709,
    }
}

fn recorder_loop(mut rec: Recording, rx: Receiver<RecMsg>, shared: Arc<Shared>) {
    let mut last_update = Instant::now();
    let mut error = None;
    while let Ok(msg) = rx.recv() {
        let res = match msg {
            RecMsg::Stop => break,
            RecMsg::Jpeg(data, at, w, h) => {
                if rec.matches(w, h) {
                    rec.push(&data, at)
                } else {
                    Ok(())
                }
            }
            RecMsg::Raw(f) => {
                if rec.matches(f.width, f.height) {
                    let rgb = f.to_rgb();
                    crate::record::encode_jpeg(&rgb, f.width, f.height, 80)
                        .and_then(|j| rec.push(&j, f.captured_at))
                } else {
                    Ok(())
                }
            }
        };
        if let Err(e) = res {
            error = Some(e.to_string());
            break;
        }
        if last_update.elapsed() > Duration::from_millis(500) {
            last_update = Instant::now();
            let info = RecordingInfo {
                files: rec.files.clone(),
                seconds: rec.elapsed().as_secs_f64(),
                bytes: rec.bytes(),
                frames: rec.frames,
            };
            shared.set_status(|s| {
                if s.recording.is_some() {
                    s.recording = Some(info);
                }
            });
        }
    }
    let files = rec.files.clone();
    if let Err(e) = rec.finish() {
        error.get_or_insert(e.to_string());
    }
    if let Some(e) = error {
        shared.set_status(|s| {
            s.recording = None;
            s.notice = Some(format!(
                "Recording stopped: {e}. Saved: {}",
                files
                    .first()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::SimScene;

    fn wait_for(svc: &VideoService, what: &str, mut f: impl FnMut(&VideoStatus) -> bool) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            if f(&svc.status()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout waiting for {what}: {:?}", svc.status().state);
    }

    fn scene() -> SceneFn {
        Arc::new(|| SimScene {
            cursor: (0.5, 0.5),
            ..Default::default()
        })
    }

    #[test]
    fn mock_mjpeg_pipeline_delivers_decoded_frames() {
        let req = VideoRequest {
            device: Some(backend::mock_device()),
            explicit: true,
            mode: ModeRequest {
                width: Some(640),
                height: Some(480),
                fps: Some(60),
                ..Default::default()
            },
            detect_no_signal: true,
        };
        let svc = VideoService::spawn(req, Some(scene()), Arc::new(|| {}));
        wait_for(&svc, "streaming", |s| {
            s.state == VideoState::Streaming && s.stats.frames > 5
        });
        let t = Instant::now();
        let mut got = None;
        while got.is_none() && t.elapsed() < Duration::from_secs(5) {
            got = svc.take_frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        let f = got.expect("frame");
        assert_eq!((f.format, f.width, f.height), (GpuFormat::Rgba, 640, 480));
        assert_eq!(f.data.len(), 640 * 480 * 4);
        // Latest-wins: without consuming for a while, only one frame waits.
        std::thread::sleep(Duration::from_millis(300));
        assert!(svc.take_frame().is_some());
        assert!(svc.take_frame().is_none());
        assert!(svc.status().stats.dropped > 0);
    }

    #[test]
    fn mock_yuyv_and_no_signal_detection() {
        let ns = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let ns2 = ns.clone();
        let scene: SceneFn = Arc::new(move || SimScene {
            no_signal: ns2.load(std::sync::atomic::Ordering::SeqCst),
            ..Default::default()
        });
        let req = VideoRequest {
            device: Some(backend::mock_device()),
            explicit: true,
            mode: ModeRequest {
                width: Some(640),
                height: Some(480),
                fps: None,
                format: kvm_core::settings::FormatPreference::Yuyv,
            },
            detect_no_signal: true,
        };
        let svc = VideoService::spawn(req, Some(scene), Arc::new(|| {}));
        wait_for(&svc, "no signal", |s| s.state == VideoState::NoSignal);
        assert_eq!(svc.status().mode.unwrap().format, PixelFormat::Yuyv);
        ns.store(false, std::sync::atomic::Ordering::SeqCst);
        wait_for(&svc, "signal", |s| s.state == VideoState::Streaming);
    }

    #[test]
    fn recording_mjpeg_passthrough() {
        let dir = std::env::temp_dir().join(format!("kvm-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.avi");
        let req = VideoRequest {
            device: Some(backend::mock_device()),
            explicit: true,
            mode: ModeRequest {
                width: Some(640),
                height: Some(480),
                fps: Some(30),
                ..Default::default()
            },
            detect_no_signal: false,
        };
        let svc = VideoService::spawn(req, Some(scene()), Arc::new(|| {}));
        wait_for(&svc, "streaming", |s| s.state == VideoState::Streaming);
        svc.start_recording(path.clone());
        wait_for(&svc, "recording", |s| {
            s.recording.as_ref().is_some_and(|r| r.frames >= 10)
        });
        svc.stop_recording();
        wait_for(&svc, "stopped", |s| s.recording.is_none());
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[0..4], b"RIFF");
        assert!(data.len() > 10_000);
    }

    #[test]
    fn stop_and_restart() {
        let req = VideoRequest {
            device: Some(backend::mock_device()),
            explicit: true,
            ..Default::default()
        };
        let svc = VideoService::spawn(req.clone(), Some(scene()), Arc::new(|| {}));
        wait_for(&svc, "streaming", |s| s.state == VideoState::Streaming);
        svc.stop();
        wait_for(&svc, "stopped", |s| s.state == VideoState::Stopped);
        svc.request(req);
        wait_for(&svc, "restart", |s| {
            s.state == VideoState::Streaming && s.open_serial >= 2
        });
    }
}
