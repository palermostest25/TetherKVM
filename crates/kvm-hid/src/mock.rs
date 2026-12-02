//! A software CH9329 for tests and the clearly labelled demo mode.
//!
//! It implements the same protocol as the chip (frame parsing, checksum
//! validation, replies, error replies, the parameter block) and simulates a
//! target computer that consumes the HID reports: an absolute/relative
//! cursor position, pressed keys, typed text and lock LEDs. Faults can be
//! injected: unplugging the adapter, powering off the chip, wrong baud rate,
//! corrupted replies and error statuses.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use kvm_core::ch9329::{self, Cmd, Parser, Status};
use kvm_core::keys::usage as u;
use parking_lot::{Condvar, Mutex};

use crate::transport::Transport;

/// The simulated target screen size used to integrate relative motion.
pub const SIM_SCREEN: (u32, u32) = (1920, 1080);

#[derive(Debug, Clone)]
pub struct SimTarget {
    /// Cursor position in target pixels.
    pub cursor: (f64, f64),
    pub buttons: u8,
    pub modifiers: u8,
    pub keys: [u8; 6],
    pub typed: String,
    pub caps_lock: bool,
    pub num_lock: bool,
    pub scroll_total: i64,
    pub clicks: u64,
    /// Count of reports per command code.
    pub reports: [u64; 16],
    /// Every keyboard report received, for tests.
    pub kb_log: Vec<(u8, [u8; 6])>,
}

impl Default for SimTarget {
    fn default() -> Self {
        Self {
            cursor: (SIM_SCREEN.0 as f64 / 2.0, SIM_SCREEN.1 as f64 / 2.0),
            buttons: 0,
            modifiers: 0,
            keys: [0; 6],
            typed: String::new(),
            caps_lock: false,
            num_lock: true,
            scroll_total: 0,
            clicks: 0,
            reports: [0; 16],
            kb_log: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MockConfig {
    pub chip_baud: u32,
    pub address: u8,
    /// Target USB side enumerated.
    pub target_usb_connected: bool,
    /// Adapter unplugged: all I/O fails.
    pub unplugged: bool,
    /// CH9329 unpowered: no replies, input ignored.
    pub powered: bool,
    /// Reply with this error status to every HID command.
    pub force_error: Option<Status>,
    /// Corrupt the checksum of every Nth reply (0 = never).
    pub corrupt_every: u32,
    /// Per-command processing delay.
    pub latency: Duration,
}

impl Default for MockConfig {
    fn default() -> Self {
        Self {
            chip_baud: 9600,
            address: 0,
            target_usb_connected: true,
            unplugged: false,
            powered: true,
            force_error: None,
            corrupt_every: 0,
            latency: Duration::ZERO,
        }
    }
}

struct Inner {
    cfg: MockConfig,
    target: SimTarget,
    para: [u8; 50],
    pending_baud: Option<u32>,
    parser: Parser,
    out: VecDeque<u8>,
    replies: u64,
    frames_received: u64,
}

/// Shared handle to inspect and manipulate the simulator.
#[derive(Clone)]
pub struct MockHandle {
    inner: Arc<(Mutex<Inner>, Condvar)>,
}

impl Default for MockHandle {
    fn default() -> Self {
        Self::new(MockConfig::default())
    }
}

impl MockHandle {
    pub fn new(cfg: MockConfig) -> Self {
        let mut para = [0u8; 50];
        para[0] = 0x80;
        para[1] = 0x80;
        para[2] = cfg.address;
        para[3..7].copy_from_slice(&cfg.chip_baud.to_be_bytes());
        para[9..11].copy_from_slice(&3u16.to_be_bytes());
        para[11..15].copy_from_slice(&[0x86, 0x1A, 0x29, 0xE1]);
        let inner = Inner {
            cfg,
            target: SimTarget::default(),
            para,
            pending_baud: None,
            parser: Parser::new(),
            out: VecDeque::new(),
            replies: 0,
            frames_received: 0,
        };
        Self {
            inner: Arc::new((Mutex::new(inner), Condvar::new())),
        }
    }

    pub fn transport(&self, baud: u32) -> MockTransport {
        MockTransport {
            handle: self.clone(),
            baud,
            name: "Simulated CH9329".into(),
        }
    }

    pub fn target(&self) -> SimTarget {
        self.inner.0.lock().target.clone()
    }
    pub fn reset_target(&self) {
        self.inner.0.lock().target = SimTarget::default();
    }
    pub fn config(&self) -> MockConfig {
        self.inner.0.lock().cfg.clone()
    }
    pub fn update(&self, f: impl FnOnce(&mut MockConfig)) {
        let mut g = self.inner.0.lock();
        f(&mut g.cfg);
        self.inner.1.notify_all();
    }
    /// Simulate a power cycle: pending SET_PARA_CFG values take effect.
    pub fn power_cycle(&self) {
        let mut g = self.inner.0.lock();
        if let Some(b) = g.pending_baud.take() {
            g.cfg.chip_baud = b;
        }
        g.target.keys = [0; 6];
        g.target.modifiers = 0;
        g.target.buttons = 0;
        g.out.clear();
        g.parser.clear();
    }
    pub fn frames_received(&self) -> u64 {
        self.inner.0.lock().frames_received
    }
}

fn usage_char(usage: u8, shift: bool) -> Option<char> {
    let us = |c: char, s: char| Some(if shift { s } else { c });
    match usage {
        0x04..=0x1D => {
            let c = (b'a' + usage - 0x04) as char;
            Some(if shift { c.to_ascii_uppercase() } else { c })
        }
        0x1E..=0x26 => us(
            (b'1' + usage - 0x1E) as char,
            ['!', '@', '#', '$', '%', '^', '&', '*', '('][(usage - 0x1E) as usize],
        ),
        0x27 => us('0', ')'),
        u::ENTER => Some('\n'),
        u::TAB => Some('\t'),
        u::SPACE => Some(' '),
        u::MINUS => us('-', '_'),
        u::EQUAL => us('=', '+'),
        u::BRACKET_LEFT => us('[', '{'),
        u::BRACKET_RIGHT => us(']', '}'),
        u::BACKSLASH => us('\\', '|'),
        u::SEMICOLON => us(';', ':'),
        u::QUOTE => us('\'', '"'),
        u::BACKQUOTE => us('`', '~'),
        u::COMMA => us(',', '<'),
        u::PERIOD => us('.', '>'),
        u::SLASH => us('/', '?'),
        _ => None,
    }
}

impl Inner {
    fn reply(&mut self, cmd: u8, data: &[u8]) {
        let mut f = ch9329::encode(self.cfg.address, cmd, data)
            .as_bytes()
            .to_vec();
        self.replies += 1;
        if self.cfg.corrupt_every > 0 && self.replies.is_multiple_of(self.cfg.corrupt_every as u64)
        {
            *f.last_mut().unwrap() ^= 0x5A;
        }
        self.out.extend(f);
    }

    fn on_keyboard(&mut self, d: &[u8]) {
        let mods = d[0];
        let mut keys = [0u8; 6];
        keys.copy_from_slice(&d[2..8]);
        let t = &mut self.target;
        for &k in keys.iter().filter(|&&k| k != 0) {
            if !t.keys.contains(&k) {
                // Newly pressed key.
                let shift = mods & 0x22 != 0;
                match k {
                    u::CAPS_LOCK => t.caps_lock = !t.caps_lock,
                    u::NUM_LOCK => t.num_lock = !t.num_lock,
                    u::BACKSPACE => {
                        t.typed.pop();
                    }
                    _ => {
                        if mods & !0x22 == 0 {
                            if let Some(mut c) = usage_char(k, shift) {
                                if t.caps_lock && c.is_ascii_alphabetic() {
                                    c = if shift {
                                        c.to_ascii_lowercase()
                                    } else {
                                        c.to_ascii_uppercase()
                                    };
                                }
                                t.typed.push(c);
                                if t.typed.len() > 4096 {
                                    t.typed.drain(..1024);
                                }
                            }
                        }
                    }
                }
            }
        }
        t.modifiers = mods;
        t.keys = keys;
        t.kb_log.push((mods, keys));
        if t.kb_log.len() > 10_000 {
            t.kb_log.drain(..5_000);
        }
    }

    fn on_buttons(&mut self, b: u8) {
        let t = &mut self.target;
        if b & !t.buttons & 0x01 != 0 {
            t.clicks += 1;
        }
        t.buttons = b;
    }

    fn handle(&mut self, frame: ch9329::Reply) {
        self.frames_received += 1;
        let addr_ok = frame.addr == self.cfg.address || self.cfg.address == 0 || frame.addr == 0xFF;
        if !addr_ok {
            return;
        }
        let silent = frame.addr == 0xFF && self.cfg.address != 0;
        let code = frame.raw_cmd;
        self.target.reports[(code & 0x0F) as usize] += 1;
        let Some(cmd) = Cmd::from_code(code).filter(|_| code < 0x40) else {
            if !silent {
                self.reply(code | 0xC0, &[Status::ErrCmd.to_byte()]);
            }
            return;
        };
        let d = frame.data.as_slice();
        let hid = matches!(
            cmd,
            Cmd::SendKbGeneral | Cmd::SendKbMedia | Cmd::SendMsAbs | Cmd::SendMsRel
        );
        if hid {
            if let Some(st) = self.cfg.force_error {
                self.reply(code | 0xC0, &[st.to_byte()]);
                return;
            }
        }
        let para_err = |s: &mut Inner| s.reply(code | 0xC0, &[Status::ErrPara.to_byte()]);
        match cmd {
            Cmd::GetInfo => {
                let leds = (self.target.num_lock as u8) | ((self.target.caps_lock as u8) << 1);
                let info = [
                    0x30,
                    self.cfg.target_usb_connected as u8,
                    leds,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                self.reply(code | 0x80, &info);
                return;
            }
            Cmd::SendKbGeneral => {
                if d.len() != 8 || d[1] != 0 {
                    return para_err(self);
                }
                self.on_keyboard(d);
            }
            Cmd::SendKbMedia => {
                if !(d.len() == 2 && d[0] == 1 || d.len() == 4 && d[0] == 2) {
                    return para_err(self);
                }
            }
            Cmd::SendMsAbs => {
                if d.len() != 7 || d[0] != 0x02 {
                    return para_err(self);
                }
                let x = u16::from_le_bytes([d[2], d[3]]) as f64;
                let y = u16::from_le_bytes([d[4], d[5]]) as f64;
                self.target.cursor = (
                    x * SIM_SCREEN.0 as f64 / 4096.0,
                    y * SIM_SCREEN.1 as f64 / 4096.0,
                );
                self.on_buttons(d[1]);
                self.target.scroll_total += d[6] as i8 as i64;
            }
            Cmd::SendMsRel => {
                if d.len() != 5 || d[0] != 0x01 {
                    return para_err(self);
                }
                let (cx, cy) = self.target.cursor;
                self.target.cursor = (
                    (cx + d[2] as i8 as f64).clamp(0.0, SIM_SCREEN.0 as f64 - 1.0),
                    (cy + d[3] as i8 as f64).clamp(0.0, SIM_SCREEN.1 as f64 - 1.0),
                );
                self.on_buttons(d[1]);
                self.target.scroll_total += d[4] as i8 as i64;
            }
            Cmd::GetParaCfg => {
                let p = self.para;
                self.reply(code | 0x80, &p);
                return;
            }
            Cmd::SetParaCfg => {
                if d.len() != 50 || d[0] > 3 || d[1] > 2 {
                    return para_err(self);
                }
                self.para.copy_from_slice(d);
                // Takes effect at next power-up, as on the real chip.
                self.pending_baud = Some(u32::from_be_bytes([d[3], d[4], d[5], d[6]]));
            }
            Cmd::Reset => {
                // A soft reset does not reload parameters on the real chip
                // per the document ("next power-up"); keep the baud rate.
                self.target.keys = [0; 6];
                self.target.modifiers = 0;
                self.target.buttons = 0;
            }
            Cmd::SetDefaultCfg => {
                self.pending_baud = Some(9600);
            }
            Cmd::GetUsbString => {
                let s = b"TetherKVM Sim";
                let mut v = vec![d.first().copied().unwrap_or(0), s.len() as u8];
                v.extend_from_slice(s);
                self.reply(code | 0x80, &v);
                return;
            }
            Cmd::SetUsbString | Cmd::SendMyHid | Cmd::ReadMyHid => {}
        }
        if !silent {
            self.reply(code | 0x80, &[Status::Success.to_byte()]);
        }
    }
}

pub struct MockTransport {
    handle: MockHandle,
    baud: u32,
    name: String,
}

impl MockTransport {
    pub fn handle(&self) -> &MockHandle {
        &self.handle
    }
}

fn unplugged() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "device unplugged (simulated)")
}

impl Transport for MockTransport {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let (lock, cv) = &*self.handle.inner;
        let mut g = lock.lock();
        if g.cfg.unplugged {
            return Err(unplugged());
        }
        if !g.cfg.powered {
            return Ok(());
        }
        if self.baud != g.cfg.chip_baud {
            // Baud mismatch: the chip sees framing garbage. Feed it a
            // scrambled stream so its parser never finds valid frames, and
            // answer with line noise.
            let noise: Vec<u8> = data.iter().map(|b| b.rotate_left(3) ^ 0xA5).collect();
            g.parser.push(&noise);
            while g.parser.next_reply().is_some() {}
            g.out.extend(noise.iter().take(3));
            cv.notify_all();
            return Ok(());
        }
        g.parser.push(data);
        let latency = g.cfg.latency;
        while let Some(f) = g.parser.next_reply() {
            g.handle(f);
        }
        drop(g);
        if !latency.is_zero() {
            std::thread::sleep(latency);
        }
        cv.notify_all();
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let (lock, cv) = &*self.handle.inner;
        let mut g = lock.lock();
        if g.cfg.unplugged {
            return Err(unplugged());
        }
        if g.out.is_empty() {
            cv.wait_for(&mut g, timeout);
        }
        if g.cfg.unplugged {
            return Err(unplugged());
        }
        let n = buf.len().min(g.out.len());
        for (i, b) in g.out.drain(..n).enumerate() {
            buf[i] = b;
        }
        Ok(n)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        let mut g = self.handle.inner.0.lock();
        if g.cfg.unplugged {
            return Err(unplugged());
        }
        g.out.clear();
        Ok(())
    }

    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.baud = baud;
        self.clear_input()
    }

    fn baud(&self) -> u32 {
        self.baud
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
