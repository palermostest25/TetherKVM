//! Serial port enumeration and CH9329 probing.

use std::time::{Duration, Instant};

use kvm_core::ch9329::{self, ChipConfig, ChipInfo, Parser};
use kvm_core::identity::{SerialPortDesc, UsbIds};

use crate::transport::{wire_time, Transport};

/// Pseudo path of the simulator in demo mode.
pub const MOCK_PATH: &str = "sim://ch9329";

/// List serial ports, with USB identity where available. Never panics,
/// returns an empty list on enumeration failure.
pub fn list_ports() -> Vec<SerialPortDesc> {
    #[cfg(target_os = "linux")]
    if !std::path::Path::new("/sys/class/tty").is_dir() {
        return Vec::new();
    }
    let ports = match std::panic::catch_unwind(serialport::available_ports) {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            log::warn!("serial enumeration failed: {e}");
            return Vec::new();
        }
        Err(_) => {
            log::warn!("serial enumeration panicked");
            return Vec::new();
        }
    };
    let mut out: Vec<SerialPortDesc> = ports
        .into_iter()
        .filter(|p| {
            // macOS lists every device twice; keep the non-blocking cu.* node.
            !(cfg!(target_os = "macos") && p.port_name.starts_with("/dev/tty."))
        })
        .filter(|p| !matches!(p.port_type, serialport::SerialPortType::BluetoothPort))
        .map(|p| {
            let usb = match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => Some(UsbIds {
                    vid: u.vid,
                    pid: u.pid,
                    serial: u.serial_number.clone().filter(|s| !s.trim().is_empty()),
                    manufacturer: u.manufacturer.clone(),
                    product: u.product.clone(),
                }),
                _ => None,
            };
            let location = usb_location(&p.port_name);
            SerialPortDesc {
                path: p.port_name,
                usb,
                location,
            }
        })
        .collect();
    // Linux lists every legacy 8250 port (/dev/ttyS0..31); hide non-USB
    // ttyS entries, they are never a KVM cable and clutter the menu.
    #[cfg(target_os = "linux")]
    out.retain(|p| p.usb.is_some() || !p.path.starts_with("/dev/ttyS"));
    out.sort_by(|a, b| {
        b.kvm_likelihood()
            .cmp(&a.kvm_likelihood())
            .then(a.path.cmp(&b.path))
    });
    out
}

/// USB topology location, e.g. "3-1.4" (Linux only; elsewhere the port path
/// is already tied to the physical port).
#[cfg(target_os = "linux")]
fn usb_location(path: &str) -> Option<String> {
    let name = std::path::Path::new(path).file_name()?.to_str()?;
    let dev = std::fs::canonicalize(format!("/sys/class/tty/{name}/device")).ok()?;
    // .../usb3/3-1/3-1.4/3-1.4:1.0/ttyUSB0  -> pick the last "N-N.N" component
    dev.ancestors()
        .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
        .find(|c| {
            c.contains('-')
                && !c.contains(':')
                && c.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        })
}

#[cfg(not(target_os = "linux"))]
fn usb_location(_path: &str) -> Option<String> {
    None
}

/// Wait for a reply to `cmd` (0x01..0x3F) for at most `timeout`. Unrelated
/// frames are skipped.
pub fn read_reply(
    t: &mut dyn Transport,
    parser: &mut Parser,
    cmd: u8,
    timeout: Duration,
) -> std::io::Result<Option<ch9329::Reply>> {
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 128];
    loop {
        while let Some(r) = parser.next_reply() {
            if r.is_reply() && r.cmd() == cmd {
                return Ok(Some(r));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        let n = t.read(&mut buf, (deadline - now).min(Duration::from_millis(50)))?;
        if n > 0 {
            parser.push(&buf[..n]);
        }
    }
}

/// Reply timeout for a command of `len` bytes with a reply of `reply_len`.
pub fn reply_timeout(baud: u32, len: usize, reply_len: usize) -> Duration {
    // Wire time both ways, plus generous chip processing and USB-serial
    // latency (FTDI defaults to a 16 ms latency timer).
    wire_time(len + reply_len, baud) * 2 + Duration::from_millis(40)
}

/// Send GET_INFO and parse the reply.
pub fn get_info(t: &mut dyn Transport, addr: u8) -> std::io::Result<Option<ChipInfo>> {
    let mut p = Parser::new();
    let f = ch9329::get_info(addr);
    t.write_all(f.as_bytes())?;
    let to = reply_timeout(t.baud(), f.as_bytes().len(), 14).max(Duration::from_millis(120));
    Ok(read_reply(t, &mut p, 0x01, to)?.and_then(|r| ChipInfo::parse(&r.data)))
}

/// Read the 50 byte parameter block.
pub fn get_config(t: &mut dyn Transport, addr: u8) -> std::io::Result<Option<ChipConfig>> {
    let mut p = Parser::new();
    let f = ch9329::get_para_cfg(addr);
    t.write_all(f.as_bytes())?;
    let to = reply_timeout(t.baud(), 6, 56).max(Duration::from_millis(200));
    Ok(read_reply(t, &mut p, 0x08, to)?.and_then(|r| ChipConfig::parse(&r.data)))
}

/// Probe for a CH9329 at the transport's current baud rate, retrying once
/// (a freshly opened chip may emit a stale frame first).
pub fn probe(t: &mut dyn Transport, addr: u8) -> std::io::Result<Option<ChipInfo>> {
    t.clear_input()?;
    for _ in 0..2 {
        if let Some(info) = get_info(t, addr)? {
            return Ok(Some(info));
        }
    }
    Ok(None)
}

/// Probe at each candidate baud rate. Returns the working rate.
pub fn detect_baud(
    t: &mut dyn Transport,
    addr: u8,
    bauds: &[u32],
) -> std::io::Result<Option<(u32, ChipInfo)>> {
    for &b in bauds {
        if t.baud() != b {
            t.set_baud(b)?;
            // Let the adapter settle after a rate change.
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(info) = probe(t, addr)? {
            return Ok(Some((b, info)));
        }
    }
    Ok(None)
}

/// Candidate baud order: the preferred rate first, then the common ones.
pub fn baud_candidates(preferred: u32, auto: bool) -> Vec<u32> {
    let mut v = vec![preferred];
    if auto {
        for b in ch9329::COMMON_BAUDS {
            if !v.contains(&b) {
                v.push(b);
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockConfig, MockHandle};

    #[test]
    fn probe_and_baud_detection_against_simulator() {
        let h = MockHandle::new(MockConfig {
            chip_baud: 115_200,
            ..Default::default()
        });
        let mut t = h.transport(9600);
        assert!(
            probe(&mut t, 0).unwrap().is_none(),
            "wrong baud must not answer"
        );
        let (b, info) = detect_baud(&mut t, 0, &baud_candidates(9600, true))
            .unwrap()
            .unwrap();
        assert_eq!(b, 115_200);
        assert!(info.target_connected);
        assert_eq!(info.version_string(), "V1.0");
        let cfg = get_config(&mut t, 0).unwrap().unwrap();
        assert_eq!(cfg.baud(), 115_200);
    }

    #[test]
    fn powered_off_chip_times_out() {
        let h = MockHandle::new(MockConfig {
            powered: false,
            ..Default::default()
        });
        let mut t = h.transport(9600);
        assert!(probe(&mut t, 0).unwrap().is_none());
    }

    #[test]
    fn unplugged_is_an_error() {
        let h = MockHandle::default();
        let mut t = h.transport(9600);
        h.update(|c| c.unplugged = true);
        assert!(probe(&mut t, 0).is_err());
    }

    #[test]
    fn candidates() {
        assert_eq!(baud_candidates(57600, false), vec![57600]);
        let c = baud_candidates(9600, true);
        assert_eq!(c[0], 9600);
        assert_eq!(c[1], 115_200);
        assert_eq!(c.len(), 6);
    }

    #[test]
    fn list_ports_does_not_panic() {
        let _ = list_ports();
    }
}
