//! CH9329 UART-to-USB-HID protocol ("protocol transmission mode", serial
//! communication mode 0).
//!
//! Implemented from the WCH document "CH9329芯片串口通信协议 V1.0".
//! Every frame on the wire, in both directions, is:
//!
//! ```text
//! HEAD(0x57 0xAB) ADDR CMD LEN DATA[LEN] SUM
//! SUM = (HEAD + ADDR + CMD + LEN + DATA) mod 256
//! ```
//!
//! The chip answers a command with `CMD | 0x80` on success and `CMD | 0xC0`
//! on failure, carrying a one byte status (see [`Status`]).  `LEN` is at most
//! 64.  The host must wait for the reply (or 500 ms) before treating a
//! command as failed.

use std::fmt;

pub const HEAD: [u8; 2] = [0x57, 0xAB];
/// Maximum DATA length allowed by the protocol.
pub const MAX_DATA: usize = 64;
/// Largest possible encoded frame.
pub const MAX_FRAME: usize = 2 + 1 + 1 + 1 + MAX_DATA + 1;
/// Default chip address. A chip at address 0 accepts any address.
pub const DEFAULT_ADDR: u8 = 0x00;
/// Broadcast address; the chip executes but never replies.
pub const BROADCAST_ADDR: u8 = 0xFF;
/// The absolute mouse coordinate space is 4096 x 4096 (0..=4095).
pub const ABS_RANGE: u32 = 4096;
/// Spec: the host treats a command as failed after 500 ms without reply.
pub const SPEC_REPLY_TIMEOUT_MS: u64 = 500;

/// Command codes (table 1 of the protocol document).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Cmd {
    GetInfo = 0x01,
    SendKbGeneral = 0x02,
    SendKbMedia = 0x03,
    SendMsAbs = 0x04,
    SendMsRel = 0x05,
    SendMyHid = 0x06,
    /// Sent unsolicited by the chip when the USB host writes custom HID data.
    ReadMyHid = 0x07,
    GetParaCfg = 0x08,
    SetParaCfg = 0x09,
    GetUsbString = 0x0A,
    SetUsbString = 0x0B,
    SetDefaultCfg = 0x0C,
    Reset = 0x0F,
}

impl Cmd {
    pub fn from_code(code: u8) -> Option<Cmd> {
        Some(match code & 0x3F {
            0x01 => Cmd::GetInfo,
            0x02 => Cmd::SendKbGeneral,
            0x03 => Cmd::SendKbMedia,
            0x04 => Cmd::SendMsAbs,
            0x05 => Cmd::SendMsRel,
            0x06 => Cmd::SendMyHid,
            0x07 => Cmd::ReadMyHid,
            0x08 => Cmd::GetParaCfg,
            0x09 => Cmd::SetParaCfg,
            0x0A => Cmd::GetUsbString,
            0x0B => Cmd::SetUsbString,
            0x0C => Cmd::SetDefaultCfg,
            0x0F => Cmd::Reset,
            _ => return None,
        })
    }
}

/// Command execution status (table 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Success,
    /// 0xE1: serial byte receive timeout.
    ErrTimeout,
    /// 0xE2: bad frame header.
    ErrHead,
    /// 0xE3: unknown command code.
    ErrCmd,
    /// 0xE4: checksum mismatch.
    ErrSum,
    /// 0xE5: parameter error.
    ErrPara,
    /// 0xE6: frame fine, execution failed.
    ErrOperate,
    Unknown(u8),
}

impl Status {
    pub fn from_byte(b: u8) -> Status {
        match b {
            0x00 => Status::Success,
            0xE1 => Status::ErrTimeout,
            0xE2 => Status::ErrHead,
            0xE3 => Status::ErrCmd,
            0xE4 => Status::ErrSum,
            0xE5 => Status::ErrPara,
            0xE6 => Status::ErrOperate,
            other => Status::Unknown(other),
        }
    }
    pub fn to_byte(self) -> u8 {
        match self {
            Status::Success => 0x00,
            Status::ErrTimeout => 0xE1,
            Status::ErrHead => 0xE2,
            Status::ErrCmd => 0xE3,
            Status::ErrSum => 0xE4,
            Status::ErrPara => 0xE5,
            Status::ErrOperate => 0xE6,
            Status::Unknown(b) => b,
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Status::Success => write!(f, "success"),
            Status::ErrTimeout => write!(f, "chip serial receive timeout (0xE1)"),
            Status::ErrHead => write!(f, "chip received bad header (0xE2)"),
            Status::ErrCmd => write!(f, "chip rejected command code (0xE3)"),
            Status::ErrSum => write!(f, "chip checksum mismatch (0xE4)"),
            Status::ErrPara => write!(f, "chip parameter error (0xE5)"),
            Status::ErrOperate => write!(f, "chip execution failed (0xE6)"),
            Status::Unknown(b) => write!(f, "unknown status 0x{b:02X}"),
        }
    }
}

/// Wrapping byte sum used as the frame checksum.
pub fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// A fully encoded frame stored inline (no heap allocation on the hot path).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    buf: [u8; MAX_FRAME],
    len: usize,
}

impl Frame {
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
    pub fn cmd(&self) -> u8 {
        self.buf[3]
    }
    pub fn data(&self) -> &[u8] {
        &self.buf[5..self.len - 1]
    }
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Frame[")?;
        for (i, b) in self.as_bytes().iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(f, "{b:02X}")?;
        }
        write!(f, "]")
    }
}

/// Encode an arbitrary frame. Data longer than [`MAX_DATA`] is a programming
/// error and is truncated (and logged) rather than panicking at runtime.
pub fn encode(addr: u8, cmd: u8, data: &[u8]) -> Frame {
    let data = if data.len() > MAX_DATA {
        log::error!("ch9329: data length {} exceeds 64, truncating", data.len());
        &data[..MAX_DATA]
    } else {
        data
    };
    let mut buf = [0u8; MAX_FRAME];
    buf[0] = HEAD[0];
    buf[1] = HEAD[1];
    buf[2] = addr;
    buf[3] = cmd;
    buf[4] = data.len() as u8;
    buf[5..5 + data.len()].copy_from_slice(data);
    let n = 5 + data.len();
    buf[n] = checksum(&buf[..n]);
    Frame { buf, len: n + 1 }
}

/// Keyboard modifier bits (byte 1 of the general keyboard packet).
pub mod modbits {
    pub const LCTRL: u8 = 0x01;
    pub const LSHIFT: u8 = 0x02;
    pub const LALT: u8 = 0x04;
    pub const LGUI: u8 = 0x08;
    pub const RCTRL: u8 = 0x10;
    pub const RSHIFT: u8 = 0x20;
    pub const RALT: u8 = 0x40;
    pub const RGUI: u8 = 0x80;
}

/// Mouse button bits. The CH9329 mouse descriptor only defines three
/// buttons; bits 3..7 must be zero.
pub mod buttonbits {
    pub const LEFT: u8 = 0x01;
    pub const RIGHT: u8 = 0x02;
    pub const MIDDLE: u8 = 0x04;
    pub const VALID: u8 = 0x07;
}

/// CMD_SEND_KB_GENERAL_DATA: modifier byte, a mandatory 0x00, six key codes.
pub fn keyboard(addr: u8, modifiers: u8, keys: &[u8; 6]) -> Frame {
    let mut d = [0u8; 8];
    d[0] = modifiers;
    d[2..8].copy_from_slice(keys);
    encode(addr, Cmd::SendKbGeneral as u8, &d)
}

/// Multimedia keys (report id 2, three bitmap bytes). Only byte 2 (transport
/// and volume) is exposed through [`MediaKey`] because the bit order of the
/// remaining two bytes is ambiguous in the published table.
pub fn media(addr: u8, bitmap: [u8; 3]) -> Frame {
    encode(
        addr,
        Cmd::SendKbMedia as u8,
        &[0x02, bitmap[0], bitmap[1], bitmap[2]],
    )
}

/// ACPI keys (report id 1): bit0 power, bit1 sleep, bit2 wake-up.
pub fn acpi(addr: u8, bits: u8) -> Frame {
    encode(addr, Cmd::SendKbMedia as u8, &[0x01, bits & 0x07])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    NextTrack,
    PrevTrack,
    Stop,
    Eject,
}

impl MediaKey {
    /// Bit within multimedia byte 2 (first bitmap byte).
    pub fn bit(self) -> u8 {
        match self {
            MediaKey::VolumeUp => 0x01,
            MediaKey::VolumeDown => 0x02,
            MediaKey::Mute => 0x04,
            MediaKey::PlayPause => 0x08,
            MediaKey::NextTrack => 0x10,
            MediaKey::PrevTrack => 0x20,
            MediaKey::Stop => 0x40,
            MediaKey::Eject => 0x80,
        }
    }
    pub const ALL: [MediaKey; 8] = [
        MediaKey::Mute,
        MediaKey::VolumeDown,
        MediaKey::VolumeUp,
        MediaKey::PrevTrack,
        MediaKey::PlayPause,
        MediaKey::NextTrack,
        MediaKey::Stop,
        MediaKey::Eject,
    ];
    pub fn label(self) -> &'static str {
        match self {
            MediaKey::VolumeUp => "Volume up",
            MediaKey::VolumeDown => "Volume down",
            MediaKey::Mute => "Mute",
            MediaKey::PlayPause => "Play / pause",
            MediaKey::NextTrack => "Next track",
            MediaKey::PrevTrack => "Previous track",
            MediaKey::Stop => "Stop",
            MediaKey::Eject => "Eject",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AcpiKey {
    Power,
    Sleep,
    Wake,
}

impl AcpiKey {
    pub fn bit(self) -> u8 {
        match self {
            AcpiKey::Power => 0x01,
            AcpiKey::Sleep => 0x02,
            AcpiKey::Wake => 0x04,
        }
    }
}

/// CMD_SEND_MS_ABS_DATA. `x`/`y` are in the chip's 0..=4095 space.
pub fn mouse_abs(addr: u8, buttons: u8, x: u16, y: u16, wheel: i8) -> Frame {
    let x = x.min((ABS_RANGE - 1) as u16);
    let y = y.min((ABS_RANGE - 1) as u16);
    let d = [
        0x02,
        buttons & buttonbits::VALID,
        (x & 0xFF) as u8,
        (x >> 8) as u8,
        (y & 0xFF) as u8,
        (y >> 8) as u8,
        wheel_byte(wheel),
    ];
    encode(addr, Cmd::SendMsAbs as u8, &d)
}

/// CMD_SEND_MS_REL_DATA. Deltas are clamped to -127..=127.
pub fn mouse_rel(addr: u8, buttons: u8, dx: i32, dy: i32, wheel: i8) -> Frame {
    let d = [
        0x01,
        buttons & buttonbits::VALID,
        clamp_i8(dx) as u8,
        clamp_i8(dy) as u8,
        wheel_byte(wheel),
    ];
    encode(addr, Cmd::SendMsRel as u8, &d)
}

/// Wheel: 0x01..=0x7F scroll up, 0x81..=0xFF scroll down. 0x80 is not a
/// defined value so -128 is clamped to -127.
fn wheel_byte(w: i8) -> u8 {
    (w.max(-127)) as u8
}

pub fn clamp_i8(v: i32) -> i8 {
    v.clamp(-127, 127) as i8
}

pub fn get_info(addr: u8) -> Frame {
    encode(addr, Cmd::GetInfo as u8, &[])
}
pub fn get_para_cfg(addr: u8) -> Frame {
    encode(addr, Cmd::GetParaCfg as u8, &[])
}
pub fn set_para_cfg(addr: u8, cfg: &ChipConfig) -> Frame {
    encode(addr, Cmd::SetParaCfg as u8, &cfg.raw)
}
pub fn reset(addr: u8) -> Frame {
    encode(addr, Cmd::Reset as u8, &[])
}
pub fn set_default_cfg(addr: u8) -> Frame {
    encode(addr, Cmd::SetDefaultCfg as u8, &[])
}
pub fn get_usb_string(addr: u8, kind: UsbStringKind) -> Frame {
    encode(addr, Cmd::GetUsbString as u8, &[kind as u8])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum UsbStringKind {
    Manufacturer = 0,
    Product = 1,
    Serial = 2,
}

/// Map a position inside a `w` x `h` area to the chip's absolute space using
/// the formula from the datasheet (`4096 * x / X_MAX`), clamped to 4095.
pub fn to_abs(pos: f64, extent: f64) -> u16 {
    if extent.is_nan() || extent <= 0.0 || !pos.is_finite() {
        return 0;
    }
    let v = (pos * ABS_RANGE as f64 / extent).floor();
    v.clamp(0.0, (ABS_RANGE - 1) as f64) as u16
}

/// A decoded reply (or unsolicited frame) from the chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub addr: u8,
    /// The raw command byte as received (includes the 0x80/0xC0 flags).
    pub raw_cmd: u8,
    pub data: Vec<u8>,
}

impl Reply {
    /// The command this frame answers.
    pub fn cmd(&self) -> u8 {
        self.raw_cmd & 0x3F
    }
    pub fn is_error(&self) -> bool {
        self.raw_cmd & 0xC0 == 0xC0
    }
    pub fn is_reply(&self) -> bool {
        self.raw_cmd & 0x80 != 0
    }
    /// For single-byte status replies.
    pub fn status(&self) -> Status {
        if self.is_error() {
            return Status::from_byte(self.data.first().copied().unwrap_or(0xFF));
        }
        match self.data.as_slice() {
            [b] => Status::from_byte(*b),
            // Data-carrying replies (GET_INFO, GET_PARA_CFG...) imply success.
            _ => Status::Success,
        }
    }
}

/// Incremental frame parser. Tolerates garbage, partial frames, bad
/// checksums and arbitrary chunking of the byte stream: malformed input is
/// skipped and counted, never panics.
#[derive(Debug, Default)]
pub struct Parser {
    buf: Vec<u8>,
    pub bad_checksums: u64,
    pub skipped_bytes: u64,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        // Bound memory if a device streams junk without ever forming a frame.
        if self.buf.len() > 4096 {
            let drop = self.buf.len() - MAX_FRAME;
            self.skipped_bytes += drop as u64;
            self.buf.drain(..drop);
        }
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Return the next complete, valid frame, if any.
    pub fn next_reply(&mut self) -> Option<Reply> {
        loop {
            // Find header.
            let start = self.buf.windows(2).position(|w| w == HEAD);
            match start {
                None => {
                    // Keep a trailing 0x57 which may be the first header byte.
                    let keep = usize::from(self.buf.last() == Some(&HEAD[0]));
                    let drop = self.buf.len() - keep;
                    self.skipped_bytes += drop as u64;
                    self.buf.drain(..drop);
                    return None;
                }
                Some(i) if i > 0 => {
                    self.skipped_bytes += i as u64;
                    self.buf.drain(..i);
                }
                Some(_) => {}
            }
            if self.buf.len() < 5 {
                return None;
            }
            let len = self.buf[4] as usize;
            if len > MAX_DATA {
                // Not a real frame; resync after this header.
                self.skipped_bytes += 2;
                self.buf.drain(..2);
                continue;
            }
            let total = 5 + len + 1;
            if self.buf.len() < total {
                return None;
            }
            let sum = checksum(&self.buf[..total - 1]);
            if sum != self.buf[total - 1] {
                self.bad_checksums += 1;
                self.skipped_bytes += 2;
                self.buf.drain(..2);
                continue;
            }
            let reply = Reply {
                addr: self.buf[2],
                raw_cmd: self.buf[3],
                data: self.buf[5..5 + len].to_vec(),
            };
            self.buf.drain(..total);
            return Some(reply);
        }
    }
}

/// Parsed CMD_GET_INFO reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChipInfo {
    /// e.g. 0x30 = V1.0, 0x31 = V1.1
    pub version: u8,
    /// The chip's USB side is enumerated by the target computer.
    pub target_connected: bool,
    pub num_lock: bool,
    pub caps_lock: bool,
    pub scroll_lock: bool,
}

impl ChipInfo {
    pub fn parse(data: &[u8]) -> Option<ChipInfo> {
        if data.len() < 3 {
            return None;
        }
        Some(ChipInfo {
            version: data[0],
            target_connected: data[1] == 0x01,
            num_lock: data[2] & 0x01 != 0,
            caps_lock: data[2] & 0x02 != 0,
            scroll_lock: data[2] & 0x04 != 0,
        })
    }
    pub fn version_string(&self) -> String {
        if (0x30..=0x39).contains(&self.version) {
            format!("V1.{}", self.version - 0x30)
        } else {
            format!("0x{:02X}", self.version)
        }
    }
}

/// The 50 byte parameter block (CMD_GET_PARA_CFG / CMD_SET_PARA_CFG).
///
/// Offsets (from the protocol document, section 2.2.8):
/// - 0: working mode (0x00-0x03 software, 0x80-0x83 set by MODE pins)
/// - 1: serial communication mode (0x00-0x02 software, 0x80-0x82 by CFG pins)
/// - 2: serial address
/// - 3..=6: baud rate, big endian
/// - 7..=8: reserved
/// - 9..=10: packet interval in ms
/// - 11..=14: USB VID and PID (byte order not stated by the document)
/// - 15..=37: ASCII mode settings, string enable flags
/// - 38..=49: reserved
///
/// Settings written with SET_PARA_CFG only take effect after the chip next
/// powers up.
#[derive(Clone, PartialEq, Eq)]
pub struct ChipConfig {
    pub raw: [u8; 50],
}

impl fmt::Debug for ChipConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChipConfig")
            .field("work_mode", &format_args!("0x{:02X}", self.work_mode()))
            .field("serial_mode", &format_args!("0x{:02X}", self.serial_mode()))
            .field("address", &self.address())
            .field("baud", &self.baud())
            .field("packet_interval_ms", &self.packet_interval_ms())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkMode {
    /// Keyboard (general + multimedia) and mouse (absolute + relative).
    KeyboardMouse,
    KeyboardOnly,
    MouseOnly,
    CustomHid,
}

impl ChipConfig {
    pub fn parse(data: &[u8]) -> Option<ChipConfig> {
        if data.len() < 50 {
            return None;
        }
        let mut raw = [0u8; 50];
        raw.copy_from_slice(&data[..50]);
        Some(ChipConfig { raw })
    }
    pub fn work_mode(&self) -> u8 {
        self.raw[0]
    }
    pub fn work_mode_kind(&self) -> WorkMode {
        match self.raw[0] & 0x03 {
            0 => WorkMode::KeyboardMouse,
            1 => WorkMode::KeyboardOnly,
            2 => WorkMode::MouseOnly,
            _ => WorkMode::CustomHid,
        }
    }
    /// True when the working mode comes from the MODE0/MODE1 pins.
    pub fn work_mode_from_pins(&self) -> bool {
        self.raw[0] & 0x80 != 0
    }
    pub fn serial_mode(&self) -> u8 {
        self.raw[1]
    }
    pub fn address(&self) -> u8 {
        self.raw[2]
    }
    pub fn baud(&self) -> u32 {
        u32::from_be_bytes([self.raw[3], self.raw[4], self.raw[5], self.raw[6]])
    }
    pub fn packet_interval_ms(&self) -> u16 {
        u16::from_be_bytes([self.raw[9], self.raw[10]])
    }
    /// The document does not state VID/PID byte order; the factory default
    /// VID is 0x1A86, which lets us detect the order actually used.
    pub fn vid_pid(&self) -> (u16, u16) {
        let le_vid = u16::from_le_bytes([self.raw[11], self.raw[12]]);
        let be_vid = u16::from_be_bytes([self.raw[11], self.raw[12]]);
        if be_vid == 0x1A86 && le_vid != 0x1A86 {
            (be_vid, u16::from_be_bytes([self.raw[13], self.raw[14]]))
        } else {
            (le_vid, u16::from_le_bytes([self.raw[13], self.raw[14]]))
        }
    }
    pub fn work_mode_label(&self) -> &'static str {
        match self.work_mode_kind() {
            WorkMode::KeyboardMouse => "Keyboard + mouse",
            WorkMode::KeyboardOnly => "Keyboard only",
            WorkMode::MouseOnly => "Mouse only",
            WorkMode::CustomHid => "Custom HID only",
        }
    }

    /// Produce a configuration suitable for KVM use at `baud`:
    /// keyboard+mouse working mode, protocol transmission serial mode, and
    /// the requested baud rate. Pin-derived modes (0x8x) are converted to the
    /// equivalent software value because SET_PARA_CFG only accepts 0x00-0x03.
    pub fn for_kvm(&self, baud: u32) -> ChipConfig {
        let mut c = self.clone();
        c.raw[0] = 0x00; // software mode 0: keyboard + mouse
        c.raw[1] = 0x00; // protocol transmission mode
        c.raw[3..7].copy_from_slice(&baud.to_be_bytes());
        c
    }
}

/// Baud rates the chip is commonly configured with, most likely first.
pub const COMMON_BAUDS: [u32; 6] = [115_200, 9_600, 57_600, 38_400, 19_200, 14_400];

#[cfg(test)]
mod tests {
    use super::*;

    // Byte-for-byte examples from the protocol document.
    #[test]
    fn datasheet_keyboard_examples() {
        let press_a = keyboard(0, 0, &[0x04, 0, 0, 0, 0, 0]);
        assert_eq!(
            press_a.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x02, 0x08, 0x00, 0x00, 0x04, 0, 0, 0, 0, 0, 0x10]
        );
        let release = keyboard(0, 0, &[0; 6]);
        assert_eq!(
            release.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x02, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0x0C]
        );
        let shift_a = keyboard(0, modbits::LSHIFT, &[0x04, 0, 0, 0, 0, 0]);
        assert_eq!(*shift_a.as_bytes().last().unwrap(), 0x12);
    }

    #[test]
    fn datasheet_media_example() {
        let mute = media(0, [0x04, 0, 0]);
        assert_eq!(
            mute.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x03, 0x04, 0x02, 0x04, 0x00, 0x00, 0x0F]
        );
        assert_eq!(MediaKey::Mute.bit(), 0x04);
        let release = media(0, [0, 0, 0]);
        assert_eq!(*release.as_bytes().last().unwrap(), 0x0B);
    }

    #[test]
    fn datasheet_abs_mouse_examples() {
        let left = mouse_abs(0, buttonbits::LEFT, 0, 0, 0);
        assert_eq!(
            left.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x04, 0x07, 0x02, 0x01, 0, 0, 0, 0, 0, 0x10]
        );
        let up = mouse_abs(0, 0, 0, 0, 0);
        assert_eq!(*up.as_bytes().last().unwrap(), 0x0F);
        // (100,100) on 1280x768 -> 320, 533
        let x = to_abs(100.0, 1280.0);
        let y = to_abs(100.0, 768.0);
        assert_eq!((x, y), (320, 533));
        let f = mouse_abs(0, 0, x, y, 0);
        assert_eq!(
            f.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x04, 0x07, 0x02, 0x00, 0x40, 0x01, 0x15, 0x02, 0x00, 0x67]
        );
        let (x, y) = (to_abs(968.0, 1280.0), to_abs(500.0, 768.0));
        assert_eq!((x, y), (3097, 2666)); // document rounds 2666.67 up to 2667
        let f = mouse_abs(0, 0, 3097, 2667, 0);
        assert_eq!(*f.as_bytes().last().unwrap(), 0xA9);
    }

    #[test]
    fn datasheet_rel_mouse_examples() {
        let left = mouse_rel(0, buttonbits::LEFT, 0, 0, 0);
        assert_eq!(
            left.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x05, 0x05, 0x01, 0x01, 0, 0, 0, 0x0E]
        );
        let up = mouse_rel(0, 0, 0, 0, 0);
        assert_eq!(*up.as_bytes().last().unwrap(), 0x0D);
        let left3 = mouse_rel(0, 0, -3, 0, 0);
        assert_eq!(
            left3.as_bytes(),
            &[0x57, 0xAB, 0x00, 0x05, 0x05, 0x01, 0x00, 0xFD, 0x00, 0x00, 0x0A]
        );
        let down5 = mouse_rel(0, 0, 0, 5, 0);
        assert_eq!(*down5.as_bytes().last().unwrap(), 0x12);
    }

    #[test]
    fn get_info_checksum_matches_document() {
        assert_eq!(
            get_info(0).as_bytes(),
            &[0x57, 0xAB, 0x00, 0x01, 0x00, 0x03]
        );
    }

    #[test]
    fn rel_clamps_and_wheel_never_0x80() {
        let f = mouse_rel(0, 0xFF, 500, -500, -128);
        let d = f.data();
        assert_eq!(d[1], 0x07, "only 3 button bits are valid");
        assert_eq!(d[2] as i8, 127);
        assert_eq!(d[3] as i8, -127);
        assert_eq!(d[4], 0x81);
    }

    #[test]
    fn abs_clamps() {
        let f = mouse_abs(0, 0, 5000, 4096, 0);
        let d = f.data();
        assert_eq!(u16::from_le_bytes([d[2], d[3]]), 4095);
        assert_eq!(u16::from_le_bytes([d[4], d[5]]), 4095);
        assert_eq!(to_abs(-5.0, 100.0), 0);
        assert_eq!(to_abs(100.0, 100.0), 4095);
        assert_eq!(to_abs(f64::NAN, 100.0), 0);
        assert_eq!(to_abs(1.0, 0.0), 0);
    }

    #[test]
    fn parser_handles_chunking_garbage_and_bad_sums() {
        let ok = encode(0, 0x82, &[0x00]);
        let bad = {
            let mut b = encode(0, 0x84, &[0x00]).as_bytes().to_vec();
            *b.last_mut().unwrap() ^= 0xFF;
            b
        };
        let mut stream = vec![0x00, 0x57, 0x13, 0xAB];
        stream.extend_from_slice(&bad);
        stream.extend_from_slice(ok.as_bytes());
        stream.extend_from_slice(&[0x57]);
        let mut p = Parser::new();
        let mut got = vec![];
        for chunk in stream.chunks(3) {
            p.push(chunk);
            while let Some(r) = p.next_reply() {
                got.push(r);
            }
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd(), 0x02);
        assert!(got[0].is_reply());
        assert_eq!(got[0].status(), Status::Success);
        assert_eq!(p.bad_checksums, 1);
    }

    #[test]
    fn parser_error_reply() {
        let mut p = Parser::new();
        p.push(encode(0, 0xC2, &[0xE4]).as_bytes());
        let r = p.next_reply().unwrap();
        assert!(r.is_error());
        assert_eq!(r.status(), Status::ErrSum);
    }

    #[test]
    fn parser_rejects_oversize_len_and_bounded_memory() {
        let mut p = Parser::new();
        p.push(&[0x57, 0xAB, 0x00, 0x81, 200, 1, 2, 3]);
        assert!(p.next_reply().is_none());
        p.push(&vec![0x11; 100_000]);
        assert!(p.next_reply().is_none());
        assert!(p.buf.len() <= MAX_FRAME);
        p.push(get_info(0).as_bytes());
        assert!(p.next_reply().is_some());
    }

    #[test]
    fn parser_fuzz_never_panics() {
        // Deterministic pseudo random stream.
        let mut s: u32 = 0x1234_5678;
        let mut p = Parser::new();
        for _ in 0..20_000 {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let b = (s & 0xFF) as u8;
            let chunk = if s & 0x100 != 0 {
                vec![0x57, 0xAB, b]
            } else {
                vec![b]
            };
            p.push(&chunk);
            while p.next_reply().is_some() {}
        }
    }

    #[test]
    fn chip_info_parse() {
        let i = ChipInfo::parse(&[0x30, 0x01, 0x02, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(i.version_string(), "V1.0");
        assert!(i.target_connected && i.caps_lock && !i.num_lock && !i.scroll_lock);
        assert!(ChipInfo::parse(&[0x30]).is_none());
    }

    #[test]
    fn config_roundtrip_and_kvm_profile() {
        let mut raw = [0u8; 50];
        raw[0] = 0x80;
        raw[1] = 0x80;
        raw[3..7].copy_from_slice(&[0x00, 0x00, 0x25, 0x80]);
        raw[9..11].copy_from_slice(&[0x00, 0x03]);
        raw[11..15].copy_from_slice(&[0x86, 0x1A, 0x29, 0xE1]);
        let c = ChipConfig::parse(&raw).unwrap();
        assert_eq!(c.baud(), 9600);
        assert!(c.work_mode_from_pins());
        assert_eq!(c.work_mode_kind(), WorkMode::KeyboardMouse);
        assert_eq!(c.packet_interval_ms(), 3);
        assert_eq!(c.vid_pid(), (0x1A86, 0xE129));
        let k = c.for_kvm(115_200);
        assert_eq!(k.baud(), 115_200);
        assert_eq!(&k.raw[3..7], &[0x00, 0x01, 0xC2, 0x00]); // matches DezKVM-Go
        assert_eq!(k.raw[0], 0x00);
        assert_eq!(k.raw[1], 0x00);
        let f = set_para_cfg(0, &k);
        assert_eq!(f.as_bytes().len(), 56);
        assert_eq!(f.data(), &k.raw);
    }

    #[test]
    fn status_codes() {
        for b in [0x00, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0x42] {
            assert_eq!(Status::from_byte(b).to_byte(), b);
        }
    }
}
