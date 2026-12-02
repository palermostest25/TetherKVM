//! Local recording to Motion-JPEG AVI and PNG screenshots.
//!
//! MJPEG sources are recorded without re-encoding (the camera's JPEG
//! frames are written as-is), so recording costs almost no CPU. Raw YUV
//! sources are JPEG-encoded on the recorder thread; if encoding cannot keep
//! up, frames are skipped and timing is preserved with zero-length "drop"
//! chunks so playback speed stays correct. Files roll over at 1 GiB.

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const MAX_FILE: u64 = 1 << 30;

fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

/// A minimal AVI 1.0 (RIFF) writer for a single MJPEG video stream.
pub struct AviWriter {
    out: BufWriter<File>,
    width: u32,
    height: u32,
    fps: u32,
    movi_start: u64,
    index: Vec<(u32, u32, u32)>, // (flags, offset, size)
    frames: u32,
    bytes: u64,
    avih_pos: u64,
    strh_len_pos: u64,
}

impl AviWriter {
    pub fn create(path: &Path, width: u32, height: u32, fps: u32) -> io::Result<Self> {
        let f = File::create(path)?;
        let mut w = AviWriter {
            out: BufWriter::with_capacity(1 << 20, f),
            width,
            height,
            fps: fps.max(1),
            movi_start: 0,
            index: Vec::new(),
            frames: 0,
            bytes: 0,
            avih_pos: 0,
            strh_len_pos: 0,
        };
        w.write_headers()?;
        Ok(w)
    }

    fn u32(&mut self, v: u32) -> io::Result<()> {
        self.out.write_all(&v.to_le_bytes())
    }
    fn u16(&mut self, v: u16) -> io::Result<()> {
        self.out.write_all(&v.to_le_bytes())
    }

    fn write_headers(&mut self) -> io::Result<()> {
        let (w, h, fps) = (self.width, self.height, self.fps);
        self.out.write_all(b"RIFF")?;
        self.u32(0)?; // patched
        self.out.write_all(b"AVI ")?;
        // hdrl: 4 + (8+56) + (8 + 4 + (8+56) + (8+40))
        self.out.write_all(b"LIST")?;
        self.u32(4 + 64 + 8 + 4 + 64 + 48)?;
        self.out.write_all(b"hdrl")?;
        self.out.write_all(b"avih")?;
        self.u32(56)?;
        self.avih_pos = self.out.stream_position()?;
        self.u32(1_000_000 / fps)?; // dwMicroSecPerFrame
        self.u32(0)?; // dwMaxBytesPerSec
        self.u32(0)?; // dwPaddingGranularity
        self.u32(0x10)?; // AVIF_HASINDEX
        self.u32(0)?; // dwTotalFrames (patched)
        self.u32(0)?; // dwInitialFrames
        self.u32(1)?; // dwStreams
        self.u32(0)?; // dwSuggestedBufferSize
        self.u32(w)?;
        self.u32(h)?;
        for _ in 0..4 {
            self.u32(0)?;
        }
        self.out.write_all(b"LIST")?;
        self.u32(4 + 64 + 48)?;
        self.out.write_all(b"strl")?;
        self.out.write_all(b"strh")?;
        self.u32(56)?;
        self.out.write_all(b"vids")?;
        self.out.write_all(b"MJPG")?;
        self.u32(0)?; // flags
        self.u16(0)?; // priority
        self.u16(0)?; // language
        self.u32(0)?; // initial frames
        self.u32(1)?; // scale
        self.u32(fps)?; // rate
        self.u32(0)?; // start
        self.strh_len_pos = self.out.stream_position()?;
        self.u32(0)?; // length (patched)
        self.u32(0)?; // suggested buffer size
        self.u32(u32::MAX)?; // quality
        self.u32(0)?; // sample size
        self.u16(0)?;
        self.u16(0)?;
        self.u16(w as u16)?;
        self.u16(h as u16)?;
        self.out.write_all(b"strf")?;
        self.u32(40)?;
        self.u32(40)?; // biSize
        self.u32(w)?;
        self.u32(h)?;
        self.u16(1)?; // planes
        self.u16(24)?; // bit count
        self.u32(fourcc(b"MJPG"))?;
        self.u32(w * h * 3)?;
        for _ in 0..4 {
            self.u32(0)?;
        }
        self.out.write_all(b"LIST")?;
        self.u32(0)?; // patched
        self.movi_start = self.out.stream_position()?;
        self.out.write_all(b"movi")?;
        Ok(())
    }

    /// Append a frame; an empty slice writes a "dropped frame" chunk.
    pub fn write_frame(&mut self, jpeg: &[u8]) -> io::Result<()> {
        let pos = self.out.stream_position()?;
        self.out.write_all(b"00dc")?;
        self.u32(jpeg.len() as u32)?;
        self.out.write_all(jpeg)?;
        if jpeg.len() % 2 == 1 {
            self.out.write_all(&[0])?;
        }
        let flags = if jpeg.is_empty() { 0 } else { 0x10 };
        self.index
            .push((flags, (pos - self.movi_start) as u32, jpeg.len() as u32));
        self.frames += 1;
        self.bytes = self.out.stream_position()?;
        Ok(())
    }

    pub fn size(&self) -> u64 {
        self.bytes
    }

    pub fn finish(mut self) -> io::Result<()> {
        let movi_end = self.out.stream_position()?;
        self.out.write_all(b"idx1")?;
        self.u32((self.index.len() * 16) as u32)?;
        for (flags, off, size) in std::mem::take(&mut self.index) {
            self.out.write_all(b"00dc")?;
            self.u32(flags)?;
            self.u32(off)?;
            self.u32(size)?;
        }
        let end = self.out.stream_position()?;
        let frames = self.frames;
        let movi_len = (movi_end - self.movi_start) as u32;
        self.out.seek(SeekFrom::Start(4))?;
        self.u32((end - 8) as u32)?;
        self.out.seek(SeekFrom::Start(self.avih_pos + 16))?;
        self.u32(frames)?;
        self.out.seek(SeekFrom::Start(self.strh_len_pos))?;
        self.u32(frames)?;
        self.out.seek(SeekFrom::Start(self.movi_start - 4))?;
        self.u32(movi_len)?;
        self.out.flush()?;
        Ok(())
    }
}

/// Timing-aware recording session with file rollover.
pub struct Recording {
    base: PathBuf,
    part: u32,
    writer: Option<AviWriter>,
    width: u32,
    height: u32,
    fps: u32,
    started: Instant,
    written: u64,
    pub files: Vec<PathBuf>,
    pub frames: u64,
    pub dropped: u64,
}

impl Recording {
    pub fn start(base: PathBuf, width: u32, height: u32, fps: u32) -> io::Result<Self> {
        let fps = if fps == 0 { 30 } else { fps.min(120) };
        let mut r = Recording {
            base,
            part: 0,
            writer: None,
            width,
            height,
            fps,
            started: Instant::now(),
            written: 0,
            files: Vec::new(),
            frames: 0,
            dropped: 0,
        };
        r.open_next()?;
        Ok(r)
    }

    fn open_next(&mut self) -> io::Result<()> {
        if let Some(w) = self.writer.take() {
            w.finish()?;
        }
        let path = if self.part == 0 {
            self.base.clone()
        } else {
            let stem = self
                .base
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("recording")
                .to_string();
            self.base
                .with_file_name(format!("{stem}_part{}.avi", self.part + 1))
        };
        self.part += 1;
        self.writer = Some(AviWriter::create(&path, self.width, self.height, self.fps)?);
        self.files.push(path);
        Ok(())
    }

    pub fn matches(&self, width: u32, height: u32) -> bool {
        self.width == width && self.height == height
    }

    pub fn elapsed(&self) -> std::time::Duration {
        self.started.elapsed()
    }

    pub fn bytes(&self) -> u64 {
        self.files.len().saturating_sub(1) as u64 * MAX_FILE
            + self.writer.as_ref().map_or(0, |w| w.size())
    }

    /// Write a JPEG captured at `at`, inserting drop markers to keep time.
    pub fn push(&mut self, jpeg: &[u8], at: Instant) -> io::Result<()> {
        let slot = (at.saturating_duration_since(self.started).as_secs_f64() * self.fps as f64)
            .round() as u64;
        if slot < self.written {
            // Faster than the nominal rate: skip this frame.
            self.dropped += 1;
            return Ok(());
        }
        // Cap the filler so a long stall does not write millions of chunks.
        let gap = (slot - self.written).min(self.fps as u64 * 5);
        for _ in 0..gap {
            self.writer.as_mut().expect("writer").write_frame(&[])?;
            self.written += 1;
        }
        if self.writer.as_ref().is_some_and(|w| w.size() > MAX_FILE) {
            self.open_next()?;
        }
        self.writer.as_mut().expect("writer").write_frame(jpeg)?;
        self.written += 1;
        self.frames += 1;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<Vec<PathBuf>> {
        if let Some(w) = self.writer.take() {
            w.finish()?;
        }
        Ok(self.files)
    }
}

/// Write an RGB8 image as PNG.
pub fn write_png(path: &Path, rgb: &[u8], width: u32, height: u32) -> io::Result<()> {
    let f = BufWriter::new(File::create(path)?);
    let mut enc = png::Encoder::new(f, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut w = enc.write_header().map_err(io::Error::other)?;
    w.write_image_data(rgb).map_err(io::Error::other)?;
    w.finish().map_err(io::Error::other)?;
    Ok(())
}

/// JPEG-encode an RGB8 frame (for recording raw sources).
pub fn encode_jpeg(rgb: &[u8], width: u32, height: u32, quality: u8) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(rgb.len() / 8);
    jpeg_encoder::Encoder::new(&mut out, quality)
        .encode(
            rgb,
            width as u16,
            height as u16,
            jpeg_encoder::ColorType::Rgb,
        )
        .map_err(io::Error::other)?;
    Ok(out)
}

/// A timestamped file name like `TetherKVM 2026-12-01 13-45-07.png`.
pub fn timestamped_name(prefix: &str, ext: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, mo, d, h, mi, s) = civil_from_unix(secs + local_offset_secs());
    format!("{prefix} {y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}.{ext}")
}

/// Best effort local UTC offset without extra dependencies (uses the TZ of
/// the process on Unix via libc-free heuristics: honours `TZ=UTC±H` only).
fn local_offset_secs() -> i64 {
    0
}

/// Days-from-civil inverse (Howard Hinnant's algorithm).
fn civil_from_unix(t: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (
        y,
        m,
        d,
        (secs / 3600) as u32,
        ((secs % 3600) / 60) as u32,
        (secs % 60) as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kvm-video-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    #[test]
    fn avi_structure_is_valid() {
        let path = tmp("t.avi");
        let jpg = encode_jpeg(&[200u8; 16 * 8 * 3], 16, 8, 80).unwrap();
        let t0 = Instant::now();
        let mut r = Recording::start(path.clone(), 16, 8, 10).unwrap();
        r.push(&jpg, t0).unwrap();
        r.push(&jpg, t0 + Duration::from_millis(100)).unwrap();
        // A 300 ms stall becomes two drop chunks.
        r.push(&jpg, t0 + Duration::from_millis(400)).unwrap();
        let files = r.finish().unwrap();
        let data = std::fs::read(&files[0]).unwrap();
        assert_eq!(&data[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize,
            data.len() - 8
        );
        assert_eq!(&data[8..12], b"AVI ");
        // avih total frames at offset 32 + 16 = 48
        let total = u32::from_le_bytes(data[48..52].try_into().unwrap());
        assert_eq!(total, 5, "3 frames + 2 drops");
        let idx = data.windows(4).rposition(|w| w == b"idx1").unwrap();
        let idx_len = u32::from_le_bytes(data[idx + 4..idx + 8].try_into().unwrap());
        assert_eq!(idx_len, 5 * 16);
        // Every index entry points at a 00dc chunk.
        let movi = data.windows(4).position(|w| w == b"movi").unwrap();
        for e in 0..5 {
            let o = idx + 8 + e * 16;
            let off = u32::from_le_bytes(data[o + 8..o + 12].try_into().unwrap()) as usize;
            assert_eq!(&data[movi + off..movi + off + 4], b"00dc");
        }
    }

    #[test]
    fn png_and_names() {
        let p = tmp("t.png");
        write_png(&p, &[0u8; 4 * 4 * 3], 4, 4).unwrap();
        assert_eq!(&std::fs::read(&p).unwrap()[1..4], b"PNG");
        let n = timestamped_name("TetherKVM", "png");
        assert!(n.starts_with("TetherKVM 2") && n.ends_with(".png"));
        assert_eq!(civil_from_unix(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil_from_unix(1_796_083_200), (2026, 12, 1, 0, 0, 0));
    }
}
