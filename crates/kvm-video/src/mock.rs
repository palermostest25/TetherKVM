//! Simulated capture device for the demo mode and tests.
//!
//! Renders a synthetic "target desktop" (gradient, window, the simulated
//! cursor and typed text supplied by a callback) and delivers it as MJPEG
//! or YUYV at the requested mode, paced in real time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::backend::{CaptureError, CaptureStream};
use crate::frame::{Mode, PixelFormat};

/// What the simulated target shows (provided by the demo HID simulator).
#[derive(Debug, Clone, Default)]
pub struct SimScene {
    /// Cursor in normalised coordinates.
    pub cursor: (f64, f64),
    pub buttons: u8,
    pub text: String,
    pub caps_lock: bool,
    /// Render the capture card's "no signal" colour bars.
    pub no_signal: bool,
}

pub type SceneFn = Arc<dyn Fn() -> SimScene + Send + Sync>;

pub fn modes() -> Vec<Mode> {
    let mut v = Vec::new();
    for (w, h) in [(1920, 1080), (1280, 720), (640, 480)] {
        v.push(Mode {
            width: w,
            height: h,
            fps: 30,
            format: PixelFormat::Mjpeg,
        });
        v.push(Mode {
            width: w,
            height: h,
            fps: 60,
            format: PixelFormat::Mjpeg,
        });
    }
    v.push(Mode {
        width: 1280,
        height: 720,
        fps: 10,
        format: PixelFormat::Yuyv,
    });
    v.push(Mode {
        width: 640,
        height: 480,
        fps: 30,
        format: PixelFormat::Yuyv,
    });
    v
}

pub struct MockStream {
    mode: Mode,
    scene: SceneFn,
    next_at: Instant,
    started: Instant,
    rgb: Vec<u8>,
}

pub fn open(mode: Mode, scene: SceneFn) -> Result<Box<dyn CaptureStream>, CaptureError> {
    if !modes().contains(&mode) {
        return Err(CaptureError::Unsupported(format!(
            "simulated device does not offer {mode}"
        )));
    }
    Ok(Box::new(MockStream {
        mode,
        scene,
        next_at: Instant::now(),
        started: Instant::now(),
        rgb: vec![0; (mode.width * mode.height * 3) as usize],
    }))
}

// A tiny 5x7 bitmap font for the simulated desktop text (ASCII 32..127).
fn glyph(c: char) -> [u8; 7] {
    const F: &[(char, [u8; 7])] = &[
        ('A', [14, 17, 17, 31, 17, 17, 17]),
        ('B', [30, 17, 17, 30, 17, 17, 30]),
        ('C', [14, 17, 16, 16, 16, 17, 14]),
        ('D', [30, 17, 17, 17, 17, 17, 30]),
        ('E', [31, 16, 16, 30, 16, 16, 31]),
        ('F', [31, 16, 16, 30, 16, 16, 16]),
        ('G', [14, 17, 16, 23, 17, 17, 15]),
        ('H', [17, 17, 17, 31, 17, 17, 17]),
        ('I', [14, 4, 4, 4, 4, 4, 14]),
        ('J', [7, 2, 2, 2, 2, 18, 12]),
        ('K', [17, 18, 20, 24, 20, 18, 17]),
        ('L', [16, 16, 16, 16, 16, 16, 31]),
        ('M', [17, 27, 21, 21, 17, 17, 17]),
        ('N', [17, 17, 25, 21, 19, 17, 17]),
        ('O', [14, 17, 17, 17, 17, 17, 14]),
        ('P', [30, 17, 17, 30, 16, 16, 16]),
        ('Q', [14, 17, 17, 17, 21, 18, 13]),
        ('R', [30, 17, 17, 30, 20, 18, 17]),
        ('S', [15, 16, 16, 14, 1, 1, 30]),
        ('T', [31, 4, 4, 4, 4, 4, 4]),
        ('U', [17, 17, 17, 17, 17, 17, 14]),
        ('V', [17, 17, 17, 17, 17, 10, 4]),
        ('W', [17, 17, 17, 21, 21, 21, 10]),
        ('X', [17, 17, 10, 4, 10, 17, 17]),
        ('Y', [17, 17, 10, 4, 4, 4, 4]),
        ('Z', [31, 1, 2, 4, 8, 16, 31]),
        ('0', [14, 17, 19, 21, 25, 17, 14]),
        ('1', [4, 12, 4, 4, 4, 4, 14]),
        ('2', [14, 17, 1, 2, 4, 8, 31]),
        ('3', [30, 1, 1, 14, 1, 1, 30]),
        ('4', [2, 6, 10, 18, 31, 2, 2]),
        ('5', [31, 16, 30, 1, 1, 17, 14]),
        ('6', [6, 8, 16, 30, 17, 17, 14]),
        ('7', [31, 1, 2, 4, 8, 8, 8]),
        ('8', [14, 17, 17, 14, 17, 17, 14]),
        ('9', [14, 17, 17, 15, 1, 2, 12]),
        ('.', [0, 0, 0, 0, 0, 12, 12]),
        (',', [0, 0, 0, 0, 12, 4, 8]),
        ('!', [4, 4, 4, 4, 4, 0, 4]),
        ('?', [14, 17, 1, 2, 4, 0, 4]),
        (':', [0, 12, 12, 0, 12, 12, 0]),
        ('-', [0, 0, 0, 31, 0, 0, 0]),
        ('_', [0, 0, 0, 0, 0, 0, 31]),
        ('/', [1, 1, 2, 4, 8, 16, 16]),
        ('>', [8, 4, 2, 1, 2, 4, 8]),
        ('<', [2, 4, 8, 16, 8, 4, 2]),
        ('=', [0, 0, 31, 0, 31, 0, 0]),
        ('+', [0, 4, 4, 31, 4, 4, 0]),
        ('(', [2, 4, 8, 8, 8, 4, 2]),
        (')', [8, 4, 2, 2, 2, 4, 8]),
        ('\'', [4, 4, 8, 0, 0, 0, 0]),
        ('"', [10, 10, 0, 0, 0, 0, 0]),
        ('#', [10, 10, 31, 10, 31, 10, 10]),
        ('@', [14, 17, 23, 21, 23, 16, 14]),
        ('$', [4, 15, 20, 14, 5, 30, 4]),
        ('%', [24, 25, 2, 4, 8, 19, 3]),
        ('*', [0, 4, 21, 14, 21, 4, 0]),
        ('~', [0, 0, 8, 21, 2, 0, 0]),
        (';', [0, 12, 12, 0, 12, 4, 8]),
        ('[', [14, 8, 8, 8, 8, 8, 14]),
        (']', [14, 2, 2, 2, 2, 2, 14]),
        ('|', [4, 4, 4, 4, 4, 4, 4]),
        ('&', [12, 18, 20, 8, 21, 18, 13]),
        ('^', [4, 10, 17, 0, 0, 0, 0]),
        ('`', [8, 4, 2, 0, 0, 0, 0]),
        ('\\', [16, 16, 8, 4, 2, 1, 1]),
        ('{', [2, 4, 4, 8, 4, 4, 2]),
        ('}', [8, 4, 4, 2, 4, 4, 8]),
    ];
    let up = c.to_ascii_uppercase();
    F.iter()
        .find(|(ch, _)| *ch == up)
        .map(|(_, g)| *g)
        .unwrap_or([0; 7])
}

impl MockStream {
    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        let (w, h) = (self.mode.width as i64, self.mode.height as i64);
        if x >= 0 && y >= 0 && x < w && y < h {
            let i = ((y * w + x) * 3) as usize;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    fn fill(&mut self, x0: i64, y0: i64, w: i64, h: i64, c: [u8; 3]) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.put(x, y, c);
            }
        }
    }

    fn text(&mut self, s: &str, x0: i64, y0: i64, scale: i64, c: [u8; 3]) {
        let (mut x, mut y) = (x0, y0);
        for ch in s.chars() {
            if ch == '\n' || x > self.mode.width as i64 - 6 * scale - x0 {
                x = x0;
                y += 9 * scale;
                if ch == '\n' {
                    continue;
                }
            }
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        self.fill(x + col * scale, y + row as i64 * scale, scale, scale, c);
                    }
                }
            }
            x += 6 * scale;
        }
    }

    fn render(&mut self, scene: &SimScene, t: f64) {
        let (w, h) = (self.mode.width as i64, self.mode.height as i64);
        if scene.no_signal {
            // MS2109 style colour bars (white, yellow, cyan, green, magenta, red, blue).
            let bars = [
                [255, 255, 255],
                [255, 255, 0],
                [0, 234, 255],
                [0, 234, 0],
                [255, 32, 255],
                [255, 32, 0],
                [0, 24, 255],
            ];
            for (i, c) in bars.iter().enumerate() {
                let x0 = i as i64 * w / 7;
                let x1 = (i as i64 + 1) * w / 7;
                self.fill(x0, 0, x1 - x0, h, *c);
            }
            return;
        }
        // Desktop gradient.
        for y in 0..h {
            let g = (40.0 + 60.0 * y as f64 / h as f64) as u8;
            let row = [18, g / 2 + 20, g + 40];
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                self.rgb[i..i + 3].copy_from_slice(&row);
            }
        }
        let s = (h / 360).max(1);
        // Taskbar with a moving clock-ish indicator proving the feed is live.
        self.fill(0, h - 16 * s, w, 16 * s, [24, 26, 32]);
        let phase = (t * 0.5).fract();
        self.fill(
            (phase * (w - 40 * s) as f64) as i64,
            h - 12 * s,
            40 * s,
            8 * s,
            [90, 160, 255],
        );
        // A window with the typed text.
        let (wx, wy, ww, wh) = (w / 8, h / 8, w * 3 / 4, h * 5 / 8);
        self.fill(wx, wy, ww, wh, [238, 240, 244]);
        self.fill(wx, wy, ww, 12 * s, [60, 64, 76]);
        self.text(
            "SIMULATED TARGET - DEMO MODE",
            wx + 4 * s,
            wy + 3 * s,
            s,
            [255, 255, 255],
        );
        let tail: String = {
            let chars: Vec<char> = scene.text.chars().collect();
            let keep = 600.min(chars.len());
            chars[chars.len() - keep..].iter().collect()
        };
        let caret = if (t * 2.0).fract() < 0.5 { "_" } else { " " };
        self.text(
            &format!("{tail}{caret}"),
            wx + 6 * s,
            wy + 20 * s,
            s * 2,
            [20, 22, 28],
        );
        if scene.caps_lock {
            self.text("CAPS", wx + ww - 30 * s, wy + 3 * s, s, [255, 200, 80]);
        }
        // Cursor (arrow-ish block); colour shows the button state.
        let cx = (scene.cursor.0 * w as f64) as i64;
        let cy = (scene.cursor.1 * h as f64) as i64;
        let col = match scene.buttons {
            0 => [255, 255, 255],
            1 => [255, 80, 80],
            2 => [80, 255, 80],
            _ => [80, 160, 255],
        };
        for i in 0..14 * s {
            self.fill(cx, cy + i, (i / 2).max(1), 1, col);
        }
        self.fill(cx, cy, 1, 14 * s, [0, 0, 0]);
    }
}

impl CaptureStream for MockStream {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn next_frame(&mut self, buf: &mut Vec<u8>, timeout: Duration) -> Result<bool, CaptureError> {
        let now = Instant::now();
        if self.next_at > now {
            let wait = self.next_at - now;
            if wait > timeout {
                std::thread::sleep(timeout);
                return Ok(false);
            }
            std::thread::sleep(wait);
        }
        let interval = Duration::from_secs_f64(1.0 / self.mode.fps.max(1) as f64);
        self.next_at = (self.next_at + interval).max(Instant::now());
        let scene = (self.scene)();
        let t = self.started.elapsed().as_secs_f64();
        self.render(&scene, t);
        let (w, h) = (self.mode.width as usize, self.mode.height as usize);
        buf.clear();
        match self.mode.format {
            PixelFormat::Mjpeg => {
                let enc = jpeg_encoder::Encoder::new(&mut *buf, 80);
                enc.encode(&self.rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
                    .map_err(|e| CaptureError::Other(e.to_string()))?;
            }
            PixelFormat::Yuyv => {
                buf.extend_from_slice(&crate::convert::rgb_to_yuyv(&self.rgb, w, h))
            }
            other => {
                return Err(CaptureError::Unsupported(format!(
                    "mock cannot produce {other}"
                )))
            }
        }
        Ok(true)
    }
}
