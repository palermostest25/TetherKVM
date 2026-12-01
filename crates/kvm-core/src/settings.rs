//! Persistent user settings (TOML).
//!
//! Every field has a default and unknown fields are ignored, so settings
//! files from older or newer versions load without errors. A file that
//! cannot be parsed at all is moved aside (`settings.toml.bad`) instead of
//! being overwritten silently.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::coords::ScaleMode;
use crate::hid::MouseMode;
use crate::identity::{SerialDeviceRef, VideoDeviceRef};
use crate::layout::Layout;
use crate::macros::Macro;
use crate::modmap::ModifierMapping;
use crate::release::ReleaseShortcut;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub theme: Theme,
    pub always_on_top: bool,
    /// Hide the toolbar in fullscreen until the pointer reaches the top edge.
    pub autohide_toolbar_fullscreen: bool,
    pub toolbar_collapsed: bool,
    pub show_status_bar: bool,
    pub screenshot_dir: Option<PathBuf>,
    pub recording_dir: Option<PathBuf>,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            always_on_top: false,
            autohide_toolbar_fullscreen: true,
            toolbar_collapsed: false,
            show_status_bar: true,
            screenshot_dir: None,
            recording_dir: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FormatPreference {
    /// MJPEG at high resolutions (needed for 1080p60 on USB 2 cards), raw
    /// YUY2 when it can deliver the requested mode.
    #[default]
    Auto,
    Mjpeg,
    Yuyv,
    Nv12,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    pub device: Option<VideoDeviceRef>,
    /// Requested capture size; `None` picks the best available.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub format: FormatPreference,
    pub scale_mode: ScaleMode,
    /// Bilinear (smooth) vs nearest (sharp) scaling.
    pub smooth_scaling: bool,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
    /// Detect the capture card's "no signal" colour bars.
    pub detect_no_signal: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            device: None,
            width: None,
            height: None,
            fps: None,
            format: FormatPreference::Auto,
            scale_mode: ScaleMode::Fit,
            smooth_scaling: true,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            detect_no_signal: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HidSettings {
    pub device: Option<SerialDeviceRef>,
    /// Preferred baud rate; tried first.
    pub baud: u32,
    /// Try the other common baud rates if the preferred one gets no reply.
    pub auto_baud: bool,
    /// Chip address (0 accepts any).
    pub address: u8,
    /// Probe unknown USB serial ports automatically.
    pub auto_connect: bool,
}

impl Default for HidSettings {
    fn default() -> Self {
        Self {
            device: None,
            baud: 9600,
            auto_baud: true,
            address: 0,
            auto_connect: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseSettings {
    pub mode: MouseMode,
    /// Relative mode multiplier.
    pub sensitivity: f64,
    /// Wheel detents per notch.
    pub scroll_sensitivity: f64,
    /// Smooth-scroll pixels per detent (trackpads).
    pub scroll_pixels_per_detent: f64,
    pub invert_scroll: bool,
    /// Send horizontal scrolling as Shift+wheel (the chip has no horizontal
    /// wheel).
    pub horizontal_as_shift_wheel: bool,
    /// Send back/forward side buttons as Alt+Left / Alt+Right (the chip only
    /// supports three buttons).
    pub side_buttons_as_navigation: bool,
    /// Hide the local cursor over the video in absolute mode (the target
    /// draws its own cursor).
    pub hide_cursor_absolute: bool,
    /// In absolute mode, forward the mouse whenever it hovers over the
    /// video, without clicking to capture first (keyboard still needs a
    /// capture).
    pub absolute_hover: bool,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self {
            mode: MouseMode::Absolute,
            sensitivity: 1.0,
            scroll_sensitivity: 1.0,
            scroll_pixels_per_detent: 40.0,
            invert_scroll: false,
            horizontal_as_shift_wheel: true,
            side_buttons_as_navigation: true,
            hide_cursor_absolute: false,
            absolute_hover: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyboardSettings {
    pub release_shortcut: ReleaseShortcut,
    pub esc_hold_release: bool,
    pub esc_hold_ms: u64,
    pub modifier_mapping: ModifierMapping,
    /// Layout of the *target* computer, used for pasting text.
    pub target_layout: Layout,
    /// Delay between typed characters when pasting (ms).
    pub type_delay_ms: u64,
    /// Capture OS shortcuts (Win key, Alt+Tab...) while captured, where the
    /// platform allows it.
    pub capture_system_shortcuts: bool,
}

impl Default for KeyboardSettings {
    fn default() -> Self {
        Self {
            release_shortcut: ReleaseShortcut::default(),
            esc_hold_release: true,
            esc_hold_ms: 800,
            modifier_mapping: ModifierMapping::None,
            target_layout: Layout::Us,
            type_delay_ms: 8,
            capture_system_shortcuts: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub enabled: bool,
    /// Input device name; `None` auto-selects the capture card.
    pub input: Option<String>,
    pub output: Option<String>,
    pub volume: f32,
    pub muted: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            input: None,
            output: None,
            volume: 1.0,
            muted: false,
        }
    }
}

/// A saved combination of devices and modes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub serial: Option<SerialDeviceRef>,
    pub video: Option<VideoDeviceRef>,
    pub baud: u32,
    pub mouse_mode: MouseMode,
    pub target_layout: Layout,
    pub modifier_mapping: ModifierMapping,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            maximized: false,
        }
    }
}

pub const SETTINGS_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: GeneralSettings,
    pub video: VideoSettings,
    pub hid: HidSettings,
    pub mouse: MouseSettings,
    pub keyboard: KeyboardSettings,
    pub audio: AudioSettings,
    pub window: WindowSettings,
    pub macros: Vec<Macro>,
    pub profiles: Vec<Profile>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            general: Default::default(),
            video: Default::default(),
            hid: Default::default(),
            mouse: Default::default(),
            keyboard: Default::default(),
            audio: Default::default(),
            window: Default::default(),
            macros: crate::macros::default_macros(),
            profiles: Vec::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not encode settings: {0}")]
    Encode(#[from] toml::ser::Error),
}

/// Result of loading: the settings and an optional warning to show.
pub struct Loaded {
    pub settings: Settings,
    pub warning: Option<String>,
}

impl Settings {
    /// Clamp values edited by hand into sane ranges.
    pub fn sanitize(&mut self) {
        let m = &mut self.mouse;
        m.sensitivity = finite_or(m.sensitivity, 1.0).clamp(0.05, 20.0);
        m.scroll_sensitivity = finite_or(m.scroll_sensitivity, 1.0).clamp(0.1, 20.0);
        m.scroll_pixels_per_detent = finite_or(m.scroll_pixels_per_detent, 40.0).clamp(1.0, 1000.0);
        let k = &mut self.keyboard;
        k.esc_hold_ms = k.esc_hold_ms.clamp(200, 5000);
        k.type_delay_ms = k.type_delay_ms.min(1000);
        let v = &mut self.video;
        v.brightness = finite_or32(v.brightness, 0.0).clamp(-1.0, 1.0);
        v.contrast = finite_or32(v.contrast, 1.0).clamp(0.0, 3.0);
        v.saturation = finite_or32(v.saturation, 1.0).clamp(0.0, 3.0);
        v.gamma = finite_or32(v.gamma, 1.0).clamp(0.2, 5.0);
        let a = &mut self.audio;
        a.volume = finite_or32(a.volume, 1.0).clamp(0.0, 4.0);
        if !(300..=4_000_000).contains(&self.hid.baud) {
            self.hid.baud = 9600;
        }
        self.window.width = self.window.width.clamp(320, 16384);
        self.window.height = self.window.height.clamp(240, 16384);
    }

    pub fn load(path: &Path) -> Loaded {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded {
                settings: Settings::default(),
                warning: None,
            },
            Err(e) => Loaded {
                settings: Settings::default(),
                warning: Some(format!("Could not read settings ({e}); using defaults.")),
            },
            Ok(text) => match toml::from_str::<Settings>(&text) {
                Ok(mut s) => {
                    s.sanitize();
                    Loaded {
                        settings: s,
                        warning: None,
                    }
                }
                Err(e) => {
                    let bad = path.with_extension("toml.bad");
                    let _ = std::fs::rename(path, &bad);
                    Loaded {
                        settings: Settings::default(),
                        warning: Some(format!(
                            "Settings file was invalid and has been moved to {} ({}). Defaults are in use.",
                            bad.display(),
                            e.message()
                        )),
                    }
                }
            },
        }
    }

    /// Atomic save: write a temporary file and rename it over the old one.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

fn finite_or(v: f64, d: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        d
    }
}
fn finite_or32(v: f32, d: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::UsbIds;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kvm-core-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn roundtrip() {
        let dir = tmpdir("roundtrip");
        let path = dir.join("settings.toml");
        let mut s = Settings::default();
        s.mouse.mode = MouseMode::Relative;
        s.mouse.sensitivity = 1.75;
        s.hid.baud = 115_200;
        s.hid.device = Some(SerialDeviceRef {
            path: "/dev/ttyUSB0".into(),
            usb: Some(UsbIds {
                vid: 0x1A86,
                pid: 0x7523,
                serial: None,
                manufacturer: None,
                product: Some("USB Serial".into()),
            }),
            location: Some("1-2".into()),
        });
        s.video.device = Some(VideoDeviceRef {
            id: "/dev/video0".into(),
            name: "USB Video".into(),
            vid: Some(0x534D),
            pid: Some(0x2109),
            bus: None,
        });
        s.keyboard.target_layout = Layout::De;
        s.profiles.push(Profile {
            name: "Rack 3".into(),
            baud: 9600,
            ..Default::default()
        });
        s.save(&path).unwrap();
        let l = Settings::load(&path);
        assert!(l.warning.is_none());
        assert_eq!(l.settings, s);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tmpdir("missing");
        let l = Settings::load(&dir.join("nope.toml"));
        assert!(l.warning.is_none());
        assert_eq!(l.settings, Settings::default());
    }

    #[test]
    fn partial_and_unknown_fields() {
        let dir = tmpdir("partial");
        let path = dir.join("settings.toml");
        std::fs::write(
            &path,
            "[mouse]\nsensitivity = 2.5\nfuture_field = 3\n[unknown_section]\nx=1\n",
        )
        .unwrap();
        let l = Settings::load(&path);
        assert!(l.warning.is_none());
        assert_eq!(l.settings.mouse.sensitivity, 2.5);
        assert_eq!(l.settings.hid, HidSettings::default());
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = tmpdir("corrupt");
        let path = dir.join("settings.toml");
        std::fs::write(&path, "this is = = not toml [").unwrap();
        let l = Settings::load(&path);
        assert!(l.warning.is_some());
        assert!(!path.exists());
        assert!(dir.join("settings.toml.bad").exists());
        assert_eq!(l.settings, Settings::default());
    }

    #[test]
    fn sanitize_clamps() {
        let dir = tmpdir("sanitize");
        let path = dir.join("settings.toml");
        std::fs::write(
            &path,
            "[mouse]\nsensitivity = 1000.0\n[keyboard]\nesc_hold_ms = 1\n[hid]\nbaud = 5\n",
        )
        .unwrap();
        let s = Settings::load(&path).settings;
        assert_eq!(s.mouse.sensitivity, 20.0);
        assert_eq!(s.keyboard.esc_hold_ms, 200);
        assert_eq!(s.hid.baud, 9600);
    }
}
