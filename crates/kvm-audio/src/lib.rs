//! Capture-card audio passthrough: plays the HDMI capture card's audio
//! input on a local output device with a small, bounded buffer.
//!
//! Streams live on a dedicated thread (cpal streams are not `Send` on every
//! platform). The buffer between input and output is capped at
//! [`MAX_BUFFER_MS`]; anything older is dropped so audio latency can not
//! grow over time.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample};
use parking_lot::Mutex;

pub const TARGET_BUFFER_MS: u32 = 40;
pub const MAX_BUFFER_MS: u32 = 120;

/// Names that identify common HDMI capture card audio inputs.
const HINTS: &[&str] = &[
    "ms2109",
    "ms2130",
    "macrosilicon",
    "usb digital audio",
    "capture",
    "hdmi",
    "usb video",
    "hagibis",
    "cam link",
];

pub fn list_inputs() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|d| d.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

pub fn list_outputs() -> Vec<String> {
    let host = cpal::default_host();
    host.output_devices()
        .map(|d| d.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// Choose the capture card's input: explicit name first, otherwise a name
/// matching the video device or a known capture-card hint.
pub fn pick_input(
    names: &[String],
    explicit: Option<&str>,
    video_name: Option<&str>,
) -> Option<String> {
    if let Some(e) = explicit {
        return names.iter().find(|n| n.as_str() == e).cloned();
    }
    let lower: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    if let Some(v) = video_name
        .map(|v| v.to_ascii_lowercase())
        .filter(|v| v.len() > 3)
    {
        if let Some(i) = lower.iter().position(|n| n.contains(&v)) {
            return Some(names[i].clone());
        }
    }
    // Prefer ALSA "sysdefault"/plain names over raw hw/front variants.
    let score = |n: &str| -> i32 {
        let mut s = 0;
        if n.starts_with("sysdefault") || !n.contains(':') {
            s += 2;
        }
        if n.starts_with("hw:") || n.starts_with("front:") || n.starts_with("dsnoop") {
            s -= 1;
        }
        s
    };
    lower
        .iter()
        .enumerate()
        .filter(|(_, n)| HINTS.iter().any(|h| n.contains(h)))
        .max_by_key(|(_, n)| score(n))
        .map(|(i, _)| names[i].clone())
}

#[derive(Debug, Clone, Default)]
pub struct AudioStatus {
    pub running: bool,
    pub input: Option<String>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub sample_rate: u32,
    pub buffered_ms: u32,
    pub underruns: u64,
    pub overruns: u64,
}

struct Shared {
    buf: Mutex<VecDeque<f32>>, // interleaved stereo at the output rate
    volume: AtomicU32,
    muted: AtomicBool,
    peak: AtomicU32,
    status: Mutex<AudioStatus>,
    stop: AtomicBool,
}

pub struct AudioPassthrough {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl AudioPassthrough {
    /// Start playing `input` (or the auto-detected capture card) on
    /// `output` (or the default output).
    pub fn start(
        input: Option<String>,
        output: Option<String>,
        video_name: Option<String>,
        volume: f32,
        muted: bool,
    ) -> Self {
        let shared = Arc::new(Shared {
            buf: Mutex::new(VecDeque::new()),
            volume: AtomicU32::new(volume.to_bits()),
            muted: AtomicBool::new(muted),
            peak: AtomicU32::new(0),
            status: Mutex::new(AudioStatus::default()),
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                if let Err(e) = run(&s, input, output, video_name) {
                    log::warn!("audio: {e}");
                    let mut st = s.status.lock();
                    st.running = false;
                    st.error = Some(e);
                }
            })
            .ok();
        Self { shared, thread }
    }

    pub fn set_volume(&self, v: f32) {
        self.shared
            .volume
            .store(v.clamp(0.0, 4.0).to_bits(), Ordering::Relaxed);
    }
    pub fn set_muted(&self, m: bool) {
        self.shared.muted.store(m, Ordering::Relaxed);
    }
    /// Peak level of recent output (0..1), for a meter.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Ordering::Relaxed))
    }
    pub fn status(&self) -> AudioStatus {
        self.shared.status.lock().clone()
    }
}

impl Drop for AudioPassthrough {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn find_device(devs: impl Iterator<Item = cpal::Device>, name: &str) -> Option<cpal::Device> {
    devs.into_iter()
        .find(|d| d.name().map(|n| n == name).unwrap_or(false))
}

fn run(
    shared: &Arc<Shared>,
    input: Option<String>,
    output: Option<String>,
    video_name: Option<String>,
) -> Result<(), String> {
    let host = cpal::default_host();
    let names = list_inputs();
    let in_name = pick_input(&names, input.as_deref(), video_name.as_deref()).ok_or_else(|| {
        "No capture card audio input found. Choose one in Settings › Audio.".to_string()
    })?;
    let in_dev = find_device(host.input_devices().map_err(|e| e.to_string())?, &in_name)
        .ok_or_else(|| format!("Audio input '{in_name}' disappeared"))?;
    let out_dev = match &output {
        Some(n) => find_device(host.output_devices().map_err(|e| e.to_string())?, n),
        None => host.default_output_device(),
    }
    .ok_or_else(|| "No audio output device".to_string())?;
    let out_name = out_dev.name().unwrap_or_default();

    let in_cfg = in_dev
        .default_input_config()
        .map_err(|e| format!("input config: {e}"))?;
    let out_cfg = out_dev
        .default_output_config()
        .map_err(|e| format!("output config: {e}"))?;
    let in_rate = in_cfg.sample_rate().0;
    let out_rate = out_cfg.sample_rate().0;
    let in_ch = in_cfg.channels() as usize;
    let out_ch = out_cfg.channels() as usize;
    log::info!("audio: '{in_name}' {in_rate} Hz x{in_ch} -> '{out_name}' {out_rate} Hz x{out_ch}");

    let resampler = Arc::new(Mutex::new(Resampler::new(in_rate, out_rate)));
    let max_samples = (out_rate as usize * MAX_BUFFER_MS as usize / 1000) * 2;
    let target_samples = (out_rate as usize * TARGET_BUFFER_MS as usize / 1000) * 2;

    let in_stream = build_input(
        &in_dev,
        &in_cfg,
        in_ch,
        shared.clone(),
        resampler,
        max_samples,
        target_samples,
    )?;
    let out_stream = build_output(&out_dev, &out_cfg, out_ch, shared.clone(), target_samples)?;
    in_stream.play().map_err(|e| e.to_string())?;
    out_stream.play().map_err(|e| e.to_string())?;
    {
        let mut st = shared.status.lock();
        st.running = true;
        st.input = Some(in_name);
        st.output = Some(out_name);
        st.sample_rate = out_rate;
        st.error = None;
    }
    while !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        let buffered = shared.buf.lock().len();
        shared.status.lock().buffered_ms = (buffered / 2 * 1000 / out_rate.max(1) as usize) as u32;
    }
    drop(in_stream);
    drop(out_stream);
    shared.status.lock().running = false;
    Ok(())
}

/// Linear resampler producing interleaved stereo.
struct Resampler {
    step: f64,
    pos: f64,
    prev: [f32; 2],
}

impl Resampler {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            step: in_rate as f64 / out_rate.max(1) as f64,
            pos: 0.0,
            prev: [0.0; 2],
        }
    }

    /// `frames` are stereo input frames; appends output frames to `out`.
    fn process(&mut self, frames: &[[f32; 2]], out: &mut VecDeque<f32>) {
        if (self.step - 1.0).abs() < 1e-9 {
            for f in frames {
                out.push_back(f[0]);
                out.push_back(f[1]);
            }
            if let Some(l) = frames.last() {
                self.prev = *l;
            }
            return;
        }
        // Positions are relative to `prev` (index -1) followed by `frames`.
        let n = frames.len() as f64;
        while self.pos < n {
            let i = self.pos.floor();
            let t = (self.pos - i) as f32;
            let a = if i < 1.0 {
                self.prev
            } else {
                frames[i as usize - 1]
            };
            let b = frames[i as usize];
            out.push_back(a[0] + (b[0] - a[0]) * t);
            out.push_back(a[1] + (b[1] - a[1]) * t);
            self.pos += self.step;
        }
        self.pos -= n;
        if let Some(l) = frames.last() {
            self.prev = *l;
        }
    }
}

fn build_input(
    dev: &cpal::Device,
    cfg: &cpal::SupportedStreamConfig,
    ch: usize,
    shared: Arc<Shared>,
    rs: Arc<Mutex<Resampler>>,
    max: usize,
    target: usize,
) -> Result<cpal::Stream, String> {
    fn make<T: SizedSample + Send + 'static>(
        dev: &cpal::Device,
        config: cpal::StreamConfig,
        ch: usize,
        shared: Arc<Shared>,
        rs: Arc<Mutex<Resampler>>,
        max: usize,
        target: usize,
    ) -> Result<cpal::Stream, cpal::BuildStreamError>
    where
        f32: cpal::FromSample<T>,
    {
        let mut frames: Vec<[f32; 2]> = Vec::new();
        dev.build_input_stream(
            &config,
            move |data: &[T], _| {
                frames.clear();
                for f in data.chunks(ch.max(1)) {
                    let l: f32 = cpal::Sample::from_sample(f[0]);
                    let r: f32 = if ch > 1 {
                        cpal::Sample::from_sample(f[1])
                    } else {
                        l
                    };
                    frames.push([l, r]);
                }
                let mut buf = shared.buf.lock();
                rs.lock().process(&frames, &mut buf);
                if buf.len() > max {
                    let drop = buf.len() - target;
                    buf.drain(..drop & !1);
                    shared.status.lock().overruns += 1;
                }
            },
            |e| log::warn!("audio input error: {e}"),
            None,
        )
    }
    let config: cpal::StreamConfig = cfg.config();
    let r = match cfg.sample_format() {
        SampleFormat::F32 => make::<f32>(dev, config, ch, shared, rs, max, target),
        SampleFormat::I16 => make::<i16>(dev, config, ch, shared, rs, max, target),
        SampleFormat::U16 => make::<u16>(dev, config, ch, shared, rs, max, target),
        SampleFormat::I32 => make::<i32>(dev, config, ch, shared, rs, max, target),
        f => return Err(format!("unsupported input sample format {f:?}")),
    };
    r.map_err(|e| format!("cannot open audio input: {e}"))
}

fn build_output(
    dev: &cpal::Device,
    cfg: &cpal::SupportedStreamConfig,
    ch: usize,
    shared: Arc<Shared>,
    target: usize,
) -> Result<cpal::Stream, String> {
    fn make<T: SizedSample + cpal::FromSample<f32> + Send + 'static>(
        dev: &cpal::Device,
        config: cpal::StreamConfig,
        ch: usize,
        shared: Arc<Shared>,
        target: usize,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        let mut primed = false;
        dev.build_output_stream(
            &config,
            move |data: &mut [T], _| {
                let vol = f32::from_bits(shared.volume.load(Ordering::Relaxed));
                let muted = shared.muted.load(Ordering::Relaxed);
                let mut buf = shared.buf.lock();
                // Wait for a little audio before starting to avoid crackle.
                if !primed && buf.len() >= target / 2 {
                    primed = true;
                }
                let mut peak = 0.0f32;
                let mut underrun = false;
                for f in data.chunks_mut(ch.max(1)) {
                    let (l, r) = if primed && buf.len() >= 2 {
                        (
                            buf.pop_front().unwrap_or(0.0),
                            buf.pop_front().unwrap_or(0.0),
                        )
                    } else {
                        underrun |= primed;
                        (0.0, 0.0)
                    };
                    let (l, r) = if muted {
                        (0.0, 0.0)
                    } else {
                        ((l * vol).clamp(-1.0, 1.0), (r * vol).clamp(-1.0, 1.0))
                    };
                    peak = peak.max(l.abs()).max(r.abs());
                    for (i, s) in f.iter_mut().enumerate() {
                        let v = match i {
                            0 => l,
                            1 => r,
                            _ => 0.0,
                        };
                        *s = T::from_sample(if ch == 1 { (l + r) * 0.5 } else { v });
                    }
                }
                drop(buf);
                if underrun {
                    primed = false;
                    shared.status.lock().underruns += 1;
                }
                let old = f32::from_bits(shared.peak.load(Ordering::Relaxed));
                if peak > old {
                    shared.peak.store(peak.to_bits(), Ordering::Relaxed);
                }
            },
            |e| log::warn!("audio output error: {e}"),
            None,
        )
    }
    let config: cpal::StreamConfig = cfg.config();
    let r = match cfg.sample_format() {
        SampleFormat::F32 => make::<f32>(dev, config, ch, shared, target),
        SampleFormat::I16 => make::<i16>(dev, config, ch, shared, target),
        SampleFormat::U16 => make::<u16>(dev, config, ch, shared, target),
        SampleFormat::I32 => make::<i32>(dev, config, ch, shared, target),
        f => return Err(format!("unsupported output sample format {f:?}")),
    };
    r.map_err(|e| format!("cannot open audio output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_input_prefers_capture_cards() {
        let names: Vec<String> = [
            "default",
            "sysdefault:CARD=PCH",
            "hw:CARD=MS2109,DEV=0",
            "sysdefault:CARD=MS2109",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            pick_input(&names, None, None).as_deref(),
            Some("sysdefault:CARD=MS2109")
        );
        assert_eq!(
            pick_input(&names, Some("default"), None).as_deref(),
            Some("default")
        );
        assert_eq!(pick_input(&names, Some("missing"), None), None);
        let mac = vec![
            "MacBook Pro Microphone".to_string(),
            "USB Digital Audio".to_string(),
        ];
        assert_eq!(
            pick_input(&mac, None, None).as_deref(),
            Some("USB Digital Audio")
        );
        assert_eq!(pick_input(&mac[..1], None, None), None);
    }

    #[test]
    fn resampler_rates() {
        let input: Vec<[f32; 2]> = (0..480).map(|i| [i as f32, -(i as f32)]).collect();
        let mut out = VecDeque::new();
        let mut r = Resampler::new(48_000, 44_100);
        r.process(&input, &mut out);
        let frames = out.len() / 2;
        assert!((440..=442).contains(&frames), "{frames}");
        let mut out = VecDeque::new();
        let mut r = Resampler::new(48_000, 48_000);
        r.process(&input, &mut out);
        assert_eq!(out.len(), 960);
        // Monotonic interpolation.
        let mut out = VecDeque::new();
        let mut r = Resampler::new(44_100, 48_000);
        r.process(&input, &mut out);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left.windows(2).all(|w| w[1] >= w[0]));
    }
}
