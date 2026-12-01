//! Device identities that survive changing paths.
//!
//! Serial port names (`COM7`, `/dev/ttyUSB0`, `/dev/cu.usbserial-14310`) and
//! video device indices change when devices are re-plugged into another
//! port or enumerate in a different order. Devices are therefore remembered
//! by USB identity (VID, PID, serial number, product string) first, with
//! the path only used as a tie breaker. Cheap CH340 adapters have no serial
//! number, in which case the USB topology location (when the OS exposes it)
//! or the last used path disambiguates between identical adapters.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UsbIds {
    pub vid: u16,
    pub pid: u16,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub product: Option<String>,
}

/// A serial port as discovered on the system.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SerialPortDesc {
    pub path: String,
    pub usb: Option<UsbIds>,
    /// USB topology location (e.g. "1-2.3"), if known.
    pub location: Option<String>,
}

/// What we persist about a serial device the user chose.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SerialDeviceRef {
    pub path: String,
    #[serde(default)]
    pub usb: Option<UsbIds>,
    #[serde(default)]
    pub location: Option<String>,
}

impl From<&SerialPortDesc> for SerialDeviceRef {
    fn from(d: &SerialPortDesc) -> Self {
        Self {
            path: d.path.clone(),
            usb: d.usb.clone(),
            location: d.location.clone(),
        }
    }
}

/// Known USB-to-UART bridges used in CH9329 KVM cables, with a friendly name.
pub fn known_uart_bridge(vid: u16, pid: u16) -> Option<&'static str> {
    Some(match (vid, pid) {
        (0x1A86, 0x7523) => "CH340",
        (0x1A86, 0x7522) => "CH340K",
        (0x1A86, 0x5523) => "CH341",
        (0x1A86, 0x55D3) => "CH343",
        (0x1A86, 0x55D4) => "CH9102",
        (0x1A86, 0x55D2) => "CH342",
        (0x10C4, 0xEA60) => "CP210x",
        (0x0403, 0x6001) => "FT232R",
        (0x0403, 0x6015) => "FT231X",
        (0x0403, 0x6010) => "FT2232",
        (0x067B, 0x2303) | (0x067B, 0x23A3) => "PL2303",
        _ => return None,
    })
}

impl SerialPortDesc {
    pub fn is_usb(&self) -> bool {
        self.usb.is_some()
    }

    /// How likely this port is a CH9329 KVM link (higher = more likely).
    /// Ports scoring 0 are never auto-probed (Bluetooth, modems, built-in
    /// UARTs) but can still be selected manually.
    pub fn kvm_likelihood(&self) -> u32 {
        let lower = self.path.to_ascii_lowercase();
        if lower.contains("bluetooth") || lower.contains("debug-console") || lower.contains("wlan")
        {
            return 0;
        }
        match &self.usb {
            Some(u) if known_uart_bridge(u.vid, u.pid).is_some() => {
                let mut s = 80;
                if u.vid == 0x1A86 {
                    s += 10; // WCH bridge, the usual pairing with a WCH CH9329
                }
                s
            }
            Some(_) => 30,
            None => 0,
        }
    }

    pub fn display_name(&self) -> String {
        let bridge = self
            .usb
            .as_ref()
            .and_then(|u| known_uart_bridge(u.vid, u.pid));
        let product = self.usb.as_ref().and_then(|u| u.product.clone());
        match (bridge, product) {
            (Some(b), _) => format!("{} ({b})", self.path),
            (None, Some(p)) => format!("{} ({p})", self.path),
            _ => self.path.clone(),
        }
    }
}

impl SerialDeviceRef {
    /// Score how well a discovered port matches this remembered device.
    /// 0 means "not this device".
    pub fn match_score(&self, d: &SerialPortDesc) -> u32 {
        let same_path = paths_equivalent(&self.path, &d.path);
        match (&self.usb, &d.usb) {
            (Some(a), Some(b)) => {
                if a.vid != b.vid || a.pid != b.pid {
                    return 0;
                }
                let mut score = 10;
                match (&a.serial, &b.serial) {
                    (Some(x), Some(y)) if x == y => score += 100,
                    (Some(_), Some(_)) => return 0, // different physical adapter
                    _ => {}
                }
                if a.product.is_some() && a.product == b.product {
                    score += 5;
                }
                if self.location.is_some() && self.location == d.location {
                    score += 50;
                }
                if same_path {
                    score += 20;
                }
                score
            }
            (None, None) if same_path => 40,
            (None, Some(_)) if same_path => 15,
            _ => 0,
        }
    }
}

/// macOS exposes the same device as `/dev/tty.X` and `/dev/cu.X`.
pub fn paths_equivalent(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.replacen("/dev/tty.", "/dev/cu.", 1);
    norm(a) == norm(b)
}

/// Pick the best match for a remembered device among discovered ports.
pub fn best_match<'a>(
    r: &SerialDeviceRef,
    ports: &'a [SerialPortDesc],
) -> Option<&'a SerialPortDesc> {
    ports
        .iter()
        .map(|p| (r.match_score(p), p))
        .filter(|(s, _)| *s > 0)
        .max_by_key(|(s, _)| *s)
        .map(|(_, p)| p)
}

/// A video capture device as discovered.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VideoDeviceRef {
    /// Backend specific id (device path, symbolic link, unique id).
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vid: Option<u16>,
    #[serde(default)]
    pub pid: Option<u16>,
    /// Bus/topology info (e.g. "usb-0000:00:14.0-2").
    #[serde(default)]
    pub bus: Option<String>,
}

/// Known HDMI capture chips.
pub fn known_capture_card(vid: u16, pid: u16) -> Option<&'static str> {
    Some(match (vid, pid) {
        (0x534D, 0x2109) => "MacroSilicon MS2109",
        (0x345F, 0x2109) => "MacroSilicon MS2109 (gen 2)",
        (0x345F, 0x2130) => "MacroSilicon MS2130",
        (0x534D, 0x2130) => "MacroSilicon MS2130",
        (0x534D, 0x6021) => "MacroSilicon MS2106",
        (0x1164, _) => "YUAN capture",
        (0x0FD9, _) => "Elgato capture",
        (0x07CA, _) => "AVerMedia capture",
        (0x2935, _) => "Magewell capture",
        _ => return None,
    })
}

impl VideoDeviceRef {
    /// Likelihood that this is an HDMI capture card rather than a webcam.
    pub fn capture_likelihood(&self) -> u32 {
        if let (Some(v), Some(p)) = (self.vid, self.pid) {
            if known_capture_card(v, p).is_some() {
                return 100;
            }
        }
        let n = self.name.to_ascii_lowercase();
        let positive = [
            "capture",
            "hdmi",
            "ms2109",
            "ms2130",
            "usb video",
            "usb3. 0 capture",
            "cam link",
            "uvc",
            "video grabber",
            "macrosilicon",
            "usb3.0 hd",
            "hd video",
        ];
        let negative = [
            "facetime",
            "integrated",
            "webcam",
            "camera",
            "virtual",
            "obs ",
            "ir camera",
            "front",
            "rear",
            "continuity",
            "desk view",
            "snap camera",
        ];
        if negative.iter().any(|w| n.contains(w)) {
            return 5;
        }
        if positive.iter().any(|w| n.contains(w)) {
            return 60;
        }
        20
    }

    pub fn match_score(&self, d: &VideoDeviceRef) -> u32 {
        let mut s = 0;
        if self.vid.is_some() && self.vid == d.vid && self.pid == d.pid {
            s += 40;
        } else if self.vid.is_some() && d.vid.is_some() {
            return 0;
        }
        if self.name == d.name {
            s += 30;
        }
        if self.bus.is_some() && self.bus == d.bus {
            s += 20;
        }
        if self.id == d.id {
            s += 10;
        }
        if s < 30 {
            0
        } else {
            s
        }
    }
}

pub fn best_video_match<'a>(
    r: &VideoDeviceRef,
    devs: &'a [VideoDeviceRef],
) -> Option<&'a VideoDeviceRef> {
    devs.iter()
        .map(|d| (r.match_score(d), d))
        .filter(|(s, _)| *s > 0)
        .max_by_key(|(s, _)| *s)
        .map(|(_, d)| d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch340(path: &str, serial: Option<&str>, loc: Option<&str>) -> SerialPortDesc {
        SerialPortDesc {
            path: path.into(),
            usb: Some(UsbIds {
                vid: 0x1A86,
                pid: 0x7523,
                serial: serial.map(Into::into),
                manufacturer: None,
                product: Some("USB Serial".into()),
            }),
            location: loc.map(Into::into),
        }
    }

    #[test]
    fn remembered_device_found_after_path_change() {
        let chosen = ch340("/dev/ttyUSB0", None, Some("1-2"));
        let r = SerialDeviceRef::from(&chosen);
        let ports = vec![
            SerialPortDesc {
                path: "/dev/ttyS0".into(),
                usb: None,
                location: None,
            },
            ch340("/dev/ttyUSB1", None, Some("1-2")),
        ];
        assert_eq!(best_match(&r, &ports).unwrap().path, "/dev/ttyUSB1");
    }

    #[test]
    fn identical_adapters_disambiguated_by_location_then_path() {
        let r = SerialDeviceRef::from(&ch340("/dev/ttyUSB1", None, Some("1-3")));
        let ports = vec![
            ch340("/dev/ttyUSB0", None, Some("1-2")),
            ch340("/dev/ttyUSB1", None, Some("1-3")),
        ];
        assert_eq!(
            best_match(&r, &ports).unwrap().location.as_deref(),
            Some("1-3")
        );
        let r = SerialDeviceRef::from(&ch340("COM5", None, None));
        let ports = vec![ch340("COM4", None, None), ch340("COM5", None, None)];
        assert_eq!(best_match(&r, &ports).unwrap().path, "COM5");
    }

    #[test]
    fn serial_numbers_are_authoritative() {
        let r = SerialDeviceRef::from(&ch340("COM3", Some("A1"), None));
        let ports = vec![
            ch340("COM3", Some("B2"), None),
            ch340("COM9", Some("A1"), None),
        ];
        assert_eq!(best_match(&r, &ports).unwrap().path, "COM9");
        let ports = vec![ch340("COM3", Some("B2"), None)];
        assert!(best_match(&r, &ports).is_none());
    }

    #[test]
    fn macos_tty_cu_equivalence() {
        assert!(paths_equivalent(
            "/dev/tty.usbserial-1410",
            "/dev/cu.usbserial-1410"
        ));
        let r = SerialDeviceRef {
            path: "/dev/tty.usbserial-1410".into(),
            usb: None,
            location: None,
        };
        let p = SerialPortDesc {
            path: "/dev/cu.usbserial-1410".into(),
            usb: None,
            location: None,
        };
        assert!(r.match_score(&p) > 0);
    }

    #[test]
    fn likelihood_ranking() {
        assert!(ch340("x", None, None).kvm_likelihood() > 80);
        let bt = SerialPortDesc {
            path: "/dev/cu.Bluetooth-Incoming-Port".into(),
            usb: None,
            location: None,
        };
        assert_eq!(bt.kvm_likelihood(), 0);
        let cam = VideoDeviceRef {
            name: "FaceTime HD Camera".into(),
            ..Default::default()
        };
        let cap = VideoDeviceRef {
            name: "USB Video".into(),
            vid: Some(0x534D),
            pid: Some(0x2109),
            ..Default::default()
        };
        let generic = VideoDeviceRef {
            name: "USB3.0 HD Video Capture".into(),
            ..Default::default()
        };
        assert!(cap.capture_likelihood() > generic.capture_likelihood());
        assert!(generic.capture_likelihood() > cam.capture_likelihood());
    }

    #[test]
    fn video_matching() {
        let r = VideoDeviceRef {
            id: "/dev/video0".into(),
            name: "USB Video".into(),
            vid: Some(0x534D),
            pid: Some(0x2109),
            bus: Some("usb-1".into()),
        };
        let moved = VideoDeviceRef {
            id: "/dev/video2".into(),
            ..r.clone()
        };
        let other = VideoDeviceRef {
            id: "/dev/video0".into(),
            name: "Webcam".into(),
            vid: Some(0x046D),
            pid: Some(0x0825),
            bus: None,
        };
        let devs = vec![other, moved.clone()];
        assert_eq!(best_video_match(&r, &devs), Some(&moved));
        // Name-only backends (macOS/Windows without VID/PID) still match.
        let r2 = VideoDeviceRef {
            id: "x".into(),
            name: "USB Video".into(),
            ..Default::default()
        };
        let d2 = VideoDeviceRef {
            id: "y".into(),
            name: "USB Video".into(),
            ..Default::default()
        };
        assert!(r2.match_score(&d2) > 0);
    }
}
