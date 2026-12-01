//! Capture backend abstraction and dispatch to the platform implementation.

use std::time::Duration;

use kvm_core::identity::VideoDeviceRef;

use crate::frame::Mode;

#[derive(Debug, Clone, thiserror::Error)]
pub enum CaptureError {
    #[error("device not found")]
    NotFound,
    #[error("device is in use by another application")]
    Busy,
    #[error("{0}")]
    Permission(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("device disconnected")]
    Disconnected,
    #[error("{0}")]
    Other(String),
}

/// An open capture stream.
pub trait CaptureStream: Send {
    fn mode(&self) -> Mode;
    /// Wait up to `timeout` for the next frame and copy it into `buf`.
    /// Returns `Ok(false)` on timeout.
    fn next_frame(&mut self, buf: &mut Vec<u8>, timeout: Duration) -> Result<bool, CaptureError>;
}

pub const MOCK_ID: &str = "sim://video";

pub fn mock_device() -> VideoDeviceRef {
    VideoDeviceRef {
        id: MOCK_ID.into(),
        name: "Simulated capture card (demo)".into(),
        vid: None,
        pid: None,
        bus: None,
    }
}

/// Enumerate capture devices (never panics).
pub fn list_devices() -> Vec<VideoDeviceRef> {
    #[cfg(target_os = "linux")]
    return crate::linux::list_devices();
    #[cfg(target_os = "windows")]
    return crate::windows::list_devices();
    #[cfg(target_os = "macos")]
    return crate::macos::list_devices();
    #[allow(unreachable_code)]
    Vec::new()
}

pub fn list_modes(dev: &VideoDeviceRef) -> Result<Vec<Mode>, CaptureError> {
    #[cfg(target_os = "linux")]
    return crate::linux::list_modes(dev);
    #[cfg(target_os = "windows")]
    return crate::windows::list_modes(dev);
    #[cfg(target_os = "macos")]
    return crate::macos::list_modes(dev);
    #[allow(unreachable_code)]
    {
        let _ = dev;
        Err(CaptureError::Unsupported(
            "video capture is not supported on this platform".into(),
        ))
    }
}

pub fn open(dev: &VideoDeviceRef, mode: Mode) -> Result<Box<dyn CaptureStream>, CaptureError> {
    #[cfg(target_os = "linux")]
    return crate::linux::open(dev, mode);
    #[cfg(target_os = "windows")]
    return crate::windows::open(dev, mode);
    #[cfg(target_os = "macos")]
    return crate::macos::open(dev, mode);
    #[allow(unreachable_code)]
    {
        let _ = (dev, mode);
        Err(CaptureError::Unsupported(
            "video capture is not supported on this platform".into(),
        ))
    }
}

/// Camera permission state (macOS; always granted elsewhere).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Granted,
    NotDetermined,
    Denied,
}

pub fn camera_permission() -> Permission {
    #[cfg(target_os = "macos")]
    return crate::macos::permission();
    #[allow(unreachable_code)]
    Permission::Granted
}

/// Ask the OS for camera access (macOS shows its prompt once).
pub fn request_camera_permission() {
    #[cfg(target_os = "macos")]
    crate::macos::request_permission();
}

/// Parse `vid_XXXX&pid_YYYY` / `vid:pid` patterns from Windows symbolic
/// links and macOS model ids.
pub fn parse_vid_pid(s: &str) -> Option<(u16, u16)> {
    let l = s.to_ascii_lowercase();
    if let (Some(v), Some(p)) = (l.find("vid_"), l.find("pid_")) {
        let vid = u16::from_str_radix(l.get(v + 4..v + 8)?, 16).ok()?;
        let pid = u16::from_str_radix(l.get(p + 4..p + 8)?, 16).ok()?;
        return Some((vid, pid));
    }
    // macOS modelID: "UVC Camera VendorID_1452 ProductID_34068" (decimal)
    if let (Some(v), Some(p)) = (l.find("vendorid_"), l.find("productid_")) {
        let num = |i: usize| -> Option<u16> {
            let digits: String = l[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().ok()
        };
        return Some((num(v + 9)?, num(p + 10)?));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_pid_parsing() {
        assert_eq!(
            parse_vid_pid(
                r"\\?\usb#vid_534d&pid_2109&mi_00#7&2a3&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\global"
            ),
            Some((0x534D, 0x2109))
        );
        assert_eq!(
            parse_vid_pid("UVC Camera VendorID_21325 ProductID_8457"),
            Some((21325, 8457))
        );
        assert_eq!(parse_vid_pid("nothing"), None);
    }
}
