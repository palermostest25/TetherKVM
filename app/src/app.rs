//! Window, event loop and input routing.
//!
//! Input ownership is explicit:
//! * **Released** — the app's own UI gets keyboard and mouse. Clicking the
//!   video captures input (in absolute mode the click is also forwarded).
//! * **Captured** — every key and mouse event goes to the target, except the
//!   release shortcut (and a long Escape press). The pointer is locked or
//!   confined natively, so it can never wander out of the window and stop
//!   reaching the target. Losing focus always releases capture and every
//!   key/button on the target.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kvm_core::coords::{self, Placement, Rect, View};
use kvm_core::hid::{MouseButton as HidButton, MouseMode};
use kvm_core::keys::usage as u;
use kvm_core::macros;
use kvm_core::pointer::ScrollInput;
use kvm_core::release::{FilterAction, ShortcutFilter};
use kvm_core::settings::{Settings, Theme};
use kvm_hid::{Control, InputEvent, LinkState};
use kvm_video::VideoState;
use parking_lot::Mutex;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause,
    WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId, WindowLevel};

use crate::gfx::{Adjust, FrameOutcome, Gfx};
use crate::platform::{HookKey, KeyboardGrab};
use crate::session::{self, Session};
use crate::ui::{self, Action, UiState};
use crate::Args;

#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    Wake,
    HookKey(HookKey),
}

/// How the pointer is held while captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    /// Pointer locked in place (macOS, Wayland): motion comes from raw
    /// device deltas.
    Locked,
    /// Pointer confined to the window (Windows, X11).
    Confined,
    /// Neither available: best effort.
    None,
}

pub struct Capture {
    pub active: bool,
    pub grab: Grab,
    pub mode: MouseMode,
    /// Absolute mode with a locked pointer: we integrate deltas into our own
    /// pointer position (physical pixels) and draw a local cursor.
    pub virtual_pointer: Option<(f64, f64)>,
    pub keyboard_grab: Option<&'static str>,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            active: false,
            grab: Grab::None,
            mode: MouseMode::Absolute,
            virtual_pointer: None,
            keyboard_grab: None,
        }
    }
}

pub struct Stats {
    pub displayed: u64,
    pub display_fps: f32,
    fps_window: (Instant, u32),
    /// Capture-to-present latency of the last displayed frame.
    pub pipeline_latency: Duration,
    pub startup_to_window: Option<Duration>,
    pub startup_to_first_frame: Option<Duration>,
}

pub struct App {
    pub args: Args,
    proxy: EventLoopProxy<UserEvent>,
    wake_pending: Arc<AtomicBool>,
    pub settings: Settings,
    settings_path: PathBuf,
    settings_dirty: Option<Instant>,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    pub session: Session,
    pub capture: Capture,
    filter: ShortcutFilter,
    held: HashSet<KeyCode>,
    kb_grab: KeyboardGrab,
    pub view: View,
    pub placement: Option<Placement>,
    video_size: Option<(u32, u32)>,
    pub ui: UiState,
    modifiers: ModifiersState,
    pointer: Option<(f64, f64)>,
    pub fullscreen: bool,
    pub stats: Stats,
    start: Instant,
    exit_at: Option<Instant>,
    last_hid_serial: u64,
    last_video_serial: u64,
    last_status_poll: Instant,
    gfx_error: Option<String>,
    egui_wants_pointer: bool,
    pending_actions: Vec<Action>,
    next_ui_repaint: Option<Instant>,
    /// X11: raw motion from a private connection (see platform::x11_raw).
    #[cfg(target_os = "linux")]
    x11_raw: Option<crate::platform::x11_raw::RawMotion>,
}

pub fn run(args: Args) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        // No application menu: ⌘Q, ⌘W, ⌘H… must reach the target while
        // captured. The app handles ⌘Q itself when not captured.
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        builder.with_default_menu(false);
    }
    let event_loop = builder
        .build()
        .map_err(|e| format!("cannot start the windowing system: {e}"))?;
    event_loop.listen_device_events(DeviceEvents::WhenFocused);
    let mut app = App::new(args, event_loop.create_proxy());
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn settings_path(args: &Args) -> PathBuf {
    if let Some(p) = &args.settings_path {
        return p.clone();
    }
    let dir = crate::project_dirs()
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    match &args.session {
        Some(s) => dir.join(format!("settings-{}.toml", sanitize(s))),
        None => dir.join("settings.toml"),
    }
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl App {
    fn new(args: Args, proxy: EventLoopProxy<UserEvent>) -> Self {
        let start = Instant::now();
        let path = settings_path(&args);
        if args.reset_settings && path.exists() {
            let _ = std::fs::rename(&path, path.with_extension("toml.bak"));
        }
        let loaded = Settings::load(&path);
        let mut settings = loaded.settings;
        if args.demo {
            // Demo mode never touches real hardware preferences.
            settings.hid.device = None;
            settings.video.device = None;
        }
        let wake_pending = Arc::new(AtomicBool::new(false));
        let notify: session::Notify = {
            let proxy = Mutex::new(proxy.clone());
            let flag = wake_pending.clone();
            Arc::new(move || {
                if !flag.swap(true, Ordering::AcqRel) {
                    let _ = proxy.lock().send_event(UserEvent::Wake);
                }
            })
        };
        {
            let proxy = Mutex::new(proxy.clone());
            crate::platform::set_hook_sink(Box::new(move |k| {
                let _ = proxy.lock().send_event(UserEvent::HookKey(k));
            }));
        }
        // Start device discovery immediately, in parallel with GPU setup.
        let session = Session::start(&settings, args.demo, notify);
        let mut ui = UiState::new(&settings);
        if let Some(w) = loaded.warning {
            ui.toast(w);
        }
        if args.demo {
            ui.toast("Demo mode: the capture card and HID controller are simulated.".into());
        }
        let filter = ShortcutFilter::new(
            settings.keyboard.release_shortcut,
            settings.keyboard.esc_hold_release,
            settings.keyboard.esc_hold_ms,
        );
        let view = View {
            mode: settings.video.scale_mode,
            ..Default::default()
        };
        let exit_at = args.exit_after.map(|s| start + Duration::from_secs_f64(s));
        Self {
            args,
            proxy,
            wake_pending,
            settings,
            settings_path: path,
            settings_dirty: None,
            window: None,
            gfx: None,
            egui_ctx: egui::Context::default(),
            egui_state: None,
            session,
            capture: Capture::default(),
            filter,
            held: HashSet::new(),
            kb_grab: KeyboardGrab::default(),
            view,
            placement: None,
            video_size: None,
            ui,
            modifiers: ModifiersState::empty(),
            pointer: None,
            fullscreen: false,
            stats: Stats {
                displayed: 0,
                display_fps: 0.0,
                fps_window: (Instant::now(), 0),
                pipeline_latency: Duration::ZERO,
                startup_to_window: None,
                startup_to_first_frame: None,
            },
            start,
            exit_at,
            last_hid_serial: 0,
            last_video_serial: 0,
            last_status_poll: Instant::now(),
            gfx_error: None,
            egui_wants_pointer: false,
            pending_actions: Vec::new(),
            next_ui_repaint: None,
            #[cfg(target_os = "linux")]
            x11_raw: None,
        }
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty.get_or_insert(Instant::now());
    }

    fn save_settings(&mut self) {
        self.settings_dirty = None;
        if let Some(w) = &self.window {
            if !self.fullscreen && !w.is_maximized() {
                let s = w.inner_size().to_logical::<f64>(w.scale_factor());
                self.settings.window.width = s.width as u32;
                self.settings.window.height = s.height as u32;
            }
            self.settings.window.maximized = w.is_maximized();
        }
        if self.args.demo {
            return; // never persist demo state
        }
        if let Err(e) = self.settings.save(&self.settings_path) {
            log::warn!("saving settings failed: {e}");
            self.ui.toast(format!("Could not save settings: {e}"));
        }
    }

    fn window(&self) -> Option<&Arc<Window>> {
        self.window.as_ref()
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    // ----- capture -------------------------------------------------------

    pub fn start_capture(&mut self) {
        if self.capture.active {
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        let hid = self.session.hid.status();
        if !hid.is_connected() {
            self.ui.toast(match hid.state {
                LinkState::NotResponding => "The HID controller is not responding — is the target powered on?".into(),
                _ => "No HID controller connected yet. Connect the KVM USB cable (or pick a port in the HID menu).".into(),
            });
            return;
        }
        let mode = self.settings.mouse.mode;
        let try_grab = |m: CursorGrabMode| window.set_cursor_grab(m).is_ok();
        let grab = match mode {
            MouseMode::Relative => {
                if try_grab(CursorGrabMode::Locked) {
                    Grab::Locked
                } else if try_grab(CursorGrabMode::Confined) {
                    Grab::Confined
                } else {
                    Grab::None
                }
            }
            MouseMode::Absolute => {
                if try_grab(CursorGrabMode::Confined) {
                    Grab::Confined
                } else if try_grab(CursorGrabMode::Locked) {
                    Grab::Locked
                } else {
                    Grab::None
                }
            }
        };
        let virtual_pointer = if mode == MouseMode::Absolute && grab == Grab::Locked {
            Some(
                self.pointer
                    .or_else(|| {
                        self.placement.map(|p| {
                            let r = p.visible_rect();
                            (r.x + r.w / 2.0, r.y + r.h / 2.0)
                        })
                    })
                    .unwrap_or((0.0, 0.0)),
            )
        } else {
            None
        };
        let hide = mode == MouseMode::Relative
            || virtual_pointer.is_some()
            || self.settings.mouse.hide_cursor_absolute;
        window.set_cursor_visible(!hide);
        if mode == MouseMode::Relative && grab == Grab::Confined {
            self.recenter_pointer();
        }
        #[cfg(target_os = "linux")]
        if mode == MouseMode::Relative && is_x11(&window) {
            let tx = self.session.hid.input_sender();
            self.x11_raw = crate::platform::x11_raw::start(Box::new(move |dx, dy| {
                tx.send(InputEvent::MoveRel { dx, dy })
            }));
            if self.x11_raw.is_none() {
                log::warn!("XInput2 raw motion unavailable; using winit device events");
            }
        }
        let keyboard_grab = if self.settings.keyboard.capture_system_shortcuts {
            self.kb_grab.grab(&window)
        } else {
            None
        };
        self.filter = ShortcutFilter::new(
            self.settings.keyboard.release_shortcut,
            self.settings.keyboard.esc_hold_release,
            self.settings.keyboard.esc_hold_ms,
        );
        self.held.clear();
        self.capture = Capture {
            active: true,
            grab,
            mode,
            virtual_pointer,
            keyboard_grab,
        };
        log::info!("capture started: {mode:?}, pointer {grab:?}, keyboard grab {keyboard_grab:?}");
        self.ui.capture_hint_until = Some(Instant::now() + Duration::from_secs(4));
        self.request_redraw();
    }

    pub fn release_capture(&mut self, why: &str) {
        if !self.capture.active {
            return;
        }
        log::info!("capture released: {why}");
        // Nothing may stay pressed on the target.
        self.session.hid.input(InputEvent::ReleaseAll);
        if let Some(w) = self.window.clone() {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            w.set_cursor_visible(true);
            // Put the OS pointer where the virtual pointer was.
            if let Some((x, y)) = self.capture.virtual_pointer {
                let _ = w.set_cursor_position(PhysicalPosition::new(x, y));
            }
            self.kb_grab.release(&w);
        }
        #[cfg(target_os = "linux")]
        {
            self.x11_raw = None;
        }
        self.capture.active = false;
        self.capture.virtual_pointer = None;
        self.filter.reset();
        self.held.clear();
        self.request_redraw();
    }

    fn recenter_pointer(&self) {
        if let Some(w) = &self.window {
            let s = w.inner_size();
            let _ = w.set_cursor_position(PhysicalPosition::new(
                s.width as f64 / 2.0,
                s.height as f64 / 2.0,
            ));
        }
    }

    // ----- input while captured -------------------------------------------

    fn send_key(&mut self, code: KeyCode, down: bool) {
        if let Some(m) = crate::keymap::media(code) {
            self.session.hid.input(InputEvent::Media { key: m, down });
            return;
        }
        let Some(usage) = crate::keymap::usage(code) else {
            return;
        };
        if down {
            self.held.insert(code);
        } else {
            self.held.remove(&code);
        }
        // macOS reports Caps Lock as a toggle (press when turned on, release
        // when turned off); every physical tap must be a full tap.
        if cfg!(target_os = "macos") && code == KeyCode::CapsLock {
            self.session.hid.input(InputEvent::Key {
                usage: u::CAPS_LOCK,
                down: true,
            });
            self.session.hid.input(InputEvent::Key {
                usage: u::CAPS_LOCK,
                down: false,
            });
            return;
        }
        let action = self.filter.key(usage, down, Instant::now());
        self.apply_filter_action(action);
    }

    fn apply_filter_action(&mut self, action: FilterAction) {
        match action {
            FilterAction::Forward(events) => {
                let map = self.settings.keyboard.modifier_mapping;
                for (usage, down) in events {
                    self.session.hid.input(InputEvent::Key {
                        usage: map.map(usage),
                        down,
                    });
                }
            }
            FilterAction::Release => self.release_capture("release shortcut"),
        }
    }

    fn pointer_abs(&mut self, x: f64, y: f64) {
        if let Some(p) = &self.placement {
            let (nx, ny) = p.to_normalized_clamped(x, y);
            let (ax, ay) = Placement::normalized_to_abs(nx, ny);
            self.session.hid.input(InputEvent::MoveAbs { x: ax, y: ay });
        }
    }

    fn map_button(b: MouseButton) -> Option<HidButton> {
        Some(match b {
            MouseButton::Left => HidButton::Left,
            MouseButton::Right => HidButton::Right,
            MouseButton::Middle => HidButton::Middle,
            MouseButton::Back => HidButton::Back,
            MouseButton::Forward => HidButton::Forward,
            MouseButton::Other(_) => return None,
        })
    }

    fn scroll_input(delta: MouseScrollDelta, scale: f64) -> ScrollInput {
        // winit: positive x = content moves right (scrolling left). Our
        // convention: positive x = scroll right, positive y = scroll up.
        match delta {
            MouseScrollDelta::LineDelta(x, y) => ScrollInput::Lines {
                x: -(x as f64),
                y: y as f64,
            },
            MouseScrollDelta::PixelDelta(p) => ScrollInput::Pixels {
                x: -p.x / scale,
                y: p.y / scale,
            },
        }
    }

    /// Returns true if the event was consumed by capture handling.
    fn captured_window_event(&mut self, event: &WindowEvent) -> bool {
        if !self.capture.active {
            return false;
        }
        match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key,
                        state,
                        repeat,
                        ..
                    },
                is_synthetic,
                ..
            } => {
                if *is_synthetic || *repeat {
                    return true; // the target produces its own auto-repeat
                }
                if self.kb_grab.is_active() && cfg!(target_os = "windows") {
                    return true; // delivered through the hook instead
                }
                if let PhysicalKey::Code(code) = physical_key {
                    self.send_key(*code, *state == ElementState::Pressed);
                }
                true
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some((position.x, position.y));
                if self.capture.mode == MouseMode::Absolute
                    && self.capture.virtual_pointer.is_none()
                {
                    self.pointer_abs(position.x, position.y);
                }
                true
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(b) = Self::map_button(*button) {
                    self.session.hid.input(InputEvent::Button {
                        button: b,
                        down: *state == ElementState::Pressed,
                    });
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self.window().map_or(1.0, |w| w.scale_factor());
                self.session
                    .hid
                    .input(InputEvent::Scroll(Self::scroll_input(*delta, scale)));
                true
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                true
            }
            WindowEvent::CursorLeft { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::Ime(_) => true,
            _ => false,
        }
    }

    // ----- local shortcuts (not captured) ---------------------------------

    fn local_shortcut(&mut self, event_loop: &ActiveEventLoop, code: KeyCode) -> bool {
        let m = self.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.super_key()
        } else {
            m.control_key()
        };
        match code {
            KeyCode::F11 => self.toggle_fullscreen(),
            KeyCode::KeyF if cfg!(target_os = "macos") && m.super_key() && m.control_key() => {
                self.toggle_fullscreen()
            }
            KeyCode::Escape if self.fullscreen && !m.shift_key() => self.toggle_fullscreen(),
            KeyCode::KeyS if primary && m.shift_key() => self.screenshot(),
            KeyCode::KeyR if primary && m.shift_key() => self.toggle_recording(),
            KeyCode::KeyV if primary && m.shift_key() => self.paste_clipboard(),
            KeyCode::KeyK if primary && m.shift_key() => self.ui.osk_open = !self.ui.osk_open,
            KeyCode::Comma if primary => self.ui.settings_open = !self.ui.settings_open,
            KeyCode::KeyQ if cfg!(target_os = "macos") && m.super_key() => event_loop.exit(),
            KeyCode::Equal if primary => self.zoom(1.25),
            KeyCode::Minus if primary => self.zoom(0.8),
            KeyCode::Digit0 if primary => self.view.zoom = 1.0,
            _ => return false,
        }
        self.request_redraw();
        true
    }

    // ----- actions ---------------------------------------------------------

    pub fn toggle_fullscreen(&mut self) {
        let Some(w) = self.window.clone() else { return };
        self.fullscreen = !self.fullscreen;
        w.set_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
    }

    fn zoom(&mut self, factor: f64) {
        if let (Some(p), Some((fw, fh))) = (self.placement, self.video_size) {
            let vp = p.viewport;
            let (cx, cy) = self
                .pointer
                .filter(|&(x, y)| vp.contains(x, y))
                .unwrap_or((vp.x + vp.w / 2.0, vp.y + vp.h / 2.0));
            coords::zoom_at(&mut self.view, vp, fw, fh, cx, cy, factor);
        }
    }

    fn screenshot_dir(&self) -> PathBuf {
        self.settings
            .general
            .screenshot_dir
            .clone()
            .or_else(|| {
                directories::UserDirs::new()
                    .and_then(|u| u.picture_dir().map(|p| p.join("TetherKVM")))
            })
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn recording_dir(&self) -> PathBuf {
        self.settings
            .general
            .recording_dir
            .clone()
            .or_else(|| {
                directories::UserDirs::new()
                    .and_then(|u| u.video_dir().map(|p| p.join("TetherKVM")))
            })
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn screenshot(&mut self) {
        let Some(frame) = self.ui.last_frame.take() else {
            self.ui.toast("No video frame to capture yet.".into());
            return;
        };
        let dir = self.screenshot_dir();
        let path = dir.join(kvm_video::record::timestamped_name("TetherKVM", "png"));
        let (w, h) = (frame.width, frame.height);
        let rgb = frame.to_rgb();
        self.ui.last_frame = Some(frame);
        let proxy = Mutex::new(self.proxy.clone());
        let result = self.ui.background_result.clone();
        // Encode off the UI thread.
        std::thread::spawn(move || {
            let r = std::fs::create_dir_all(&dir)
                .and_then(|_| kvm_video::record::write_png(&path, &rgb, w, h));
            *result.lock() = Some(match r {
                Ok(()) => format!("Screenshot saved: {}", path.display()),
                Err(e) => format!("Screenshot failed: {e}"),
            });
            let _ = proxy.lock().send_event(UserEvent::Wake);
        });
    }

    pub fn toggle_recording(&mut self) {
        if self.session.video.status().recording.is_some() {
            self.session.video.stop_recording();
            return;
        }
        let dir = self.recording_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.ui
                .toast(format!("Cannot create {}: {e}", dir.display()));
            return;
        }
        self.session
            .video
            .start_recording(dir.join(kvm_video::record::timestamped_name("TetherKVM", "avi")));
    }

    pub fn paste_clipboard(&mut self) {
        match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(text) if !text.is_empty() => self.type_text(text),
            Ok(_) => self.ui.toast("The clipboard has no text.".into()),
            Err(e) => self.ui.toast(format!("Cannot read the clipboard: {e}")),
        }
    }

    pub fn type_text(&mut self, text: String) {
        let chars = text.chars().count();
        self.session.hid.control(Control::RunSteps {
            label: format!("Typing {chars} characters"),
            steps: vec![macros::Step::Text(text)],
            layout: self.settings.keyboard.target_layout,
            char_delay_ms: self.settings.keyboard.type_delay_ms,
        });
    }

    fn apply_hid_options(&mut self) {
        self.session
            .hid
            .control(Control::SetOptions(session::hid_options(&self.settings)));
    }

    fn handle_action(&mut self, a: Action) {
        match a {
            Action::ToggleFullscreen => self.toggle_fullscreen(),
            Action::SetAlwaysOnTop(on) => {
                self.settings.general.always_on_top = on;
                if let Some(w) = &self.window {
                    w.set_window_level(if on {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                }
                self.mark_settings_dirty();
            }
            Action::Screenshot => self.screenshot(),
            Action::ToggleRecording => self.toggle_recording(),
            Action::SelectSerial(r) => {
                self.settings.hid.device = Some(r.clone());
                self.session.hid.control(Control::Connect(r));
                self.mark_settings_dirty();
            }
            Action::DisconnectSerial => self.session.hid.control(Control::Disconnect),
            Action::RescanSerial => self.session.hid.control(Control::Rescan),
            Action::SelectVideo(d) => {
                self.settings.video.device = Some(d);
                self.settings.video.width = None;
                self.settings.video.height = None;
                self.settings.video.fps = None;
                self.session
                    .video
                    .request(session::video_request(&self.settings, true));
                self.mark_settings_dirty();
            }
            Action::SelectMode(m) => {
                self.settings.video.width = m.map(|m| m.width);
                self.settings.video.height = m.map(|m| m.height);
                self.settings.video.fps = m.map(|m| m.fps).filter(|&f| f > 0);
                self.settings.video.format = match m.map(|m| m.format) {
                    None => kvm_core::settings::FormatPreference::Auto,
                    Some(kvm_video::PixelFormat::Mjpeg) => {
                        kvm_core::settings::FormatPreference::Mjpeg
                    }
                    Some(kvm_video::PixelFormat::Nv12) => {
                        kvm_core::settings::FormatPreference::Nv12
                    }
                    Some(_) => kvm_core::settings::FormatPreference::Yuyv,
                };
                self.session
                    .video
                    .request(session::video_request(&self.settings, true));
                self.mark_settings_dirty();
            }
            Action::RescanVideo => self.session.video.rescan(),
            Action::RestartVideo => self
                .session
                .video
                .request(session::video_request(&self.settings, true)),
            Action::StopVideo => self.session.video.stop(),
            Action::Chord(s) => match macros::parse(&s) {
                Ok(steps) => self.run_steps(s, steps),
                Err(e) => self.ui.toast(format!("Invalid key combination: {e}")),
            },
            Action::RunMacro(i) => {
                if let Some(m) = self.settings.macros.get(i).cloned() {
                    match macros::parse(&m.script) {
                        Ok(steps) => self.run_steps(m.name.clone(), steps),
                        Err(e) => self
                            .ui
                            .toast(format!("Macro '{}' has an error: {e}", m.name)),
                    }
                }
            }
            Action::TypeText(t) => self.type_text(t),
            Action::PasteClipboard => self.paste_clipboard(),
            Action::CancelJob => self.session.hid.control(Control::CancelJob),
            Action::ReleaseAll => self.session.hid.input(InputEvent::ReleaseAll),
            Action::OskKey(usage, down) => self.session.hid.input(InputEvent::Key { usage, down }),
            Action::Media(m) => {
                self.session
                    .hid
                    .input(InputEvent::Media { key: m, down: true });
                self.session.hid.input(InputEvent::Media {
                    key: m,
                    down: false,
                });
            }
            Action::Acpi(k) => self.session.hid.input(InputEvent::Acpi(k)),
            Action::SetMouseMode(m) => {
                self.release_capture("mouse mode change");
                self.settings.mouse.mode = m;
                self.apply_hid_options();
                self.mark_settings_dirty();
            }
            Action::SettingsChanged => {
                self.view.mode = self.settings.video.scale_mode;
                self.apply_hid_options();
                self.mark_settings_dirty();
            }
            Action::VideoSettingsChanged => {
                self.session.video.request(session::video_request(
                    &self.settings,
                    self.settings.video.device.is_some(),
                ));
                self.mark_settings_dirty();
            }
            Action::AudioChanged => {
                self.session.apply_audio(&self.settings);
                self.mark_settings_dirty();
            }
            Action::RestartAudio => {
                #[cfg(feature = "audio")]
                self.session.restart_audio(&self.settings);
            }
            Action::ConfigureBaud(b) => self.session.hid.control(Control::ConfigureBaud(b)),
            Action::FactoryReset => self.session.hid.control(Control::FactoryReset),
            Action::ReadChipConfig => self.session.hid.control(Control::ReadChipConfig),
            Action::NewWindow => self.spawn_new_window(),
            Action::OpenPath(p) => open_path(&p),
            Action::OpenScreenshots => {
                let d = self.screenshot_dir();
                let _ = std::fs::create_dir_all(&d);
                open_path(&d);
            }
            Action::OpenRecordings => {
                let d = self.recording_dir();
                let _ = std::fs::create_dir_all(&d);
                open_path(&d);
            }
            Action::Zoom(f) => self.zoom(f),
            Action::ZoomReset => {
                self.view.zoom = 1.0;
                self.view.pan = (0.5, 0.5);
            }
            Action::ApplyProfile(i) => {
                if let Some(p) = self.settings.profiles.get(i).cloned() {
                    self.settings.hid.device = p.serial.clone();
                    self.settings.video.device = p.video.clone();
                    self.settings.hid.baud = p.baud.max(1200);
                    self.settings.mouse.mode = p.mouse_mode;
                    self.settings.keyboard.target_layout = p.target_layout;
                    self.settings.keyboard.modifier_mapping = p.modifier_mapping;
                    if let Some(s) = p.serial {
                        self.session.hid.control(Control::Connect(s));
                    }
                    self.apply_hid_options();
                    self.session
                        .video
                        .request(session::video_request(&self.settings, true));
                    self.mark_settings_dirty();
                    self.ui.toast(format!("Profile '{}' applied.", p.name));
                }
            }
        }
        self.request_redraw();
    }

    fn run_steps(&mut self, label: String, steps: Vec<macros::Step>) {
        self.session.hid.control(Control::RunSteps {
            label,
            steps,
            layout: self.settings.keyboard.target_layout,
            char_delay_ms: self.settings.keyboard.type_delay_ms,
        });
    }

    fn spawn_new_window(&mut self) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let n = (2..100)
            .find(|n| {
                let p = settings_path(&Args {
                    session: Some(format!("session{n}")),
                    ..Default::default()
                });
                !p.exists() || !self.ui.spawned_sessions.contains(n)
            })
            .unwrap_or(2);
        self.ui.spawned_sessions.push(n);
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--session").arg(format!("session{n}"));
        if self.args.demo {
            cmd.arg("--demo");
        }
        match cmd.spawn() {
            Ok(_) => self.ui.toast(format!(
                "Opened session {n} in a new window. Devices in use here are skipped there."
            )),
            Err(e) => self.ui.toast(format!("Cannot open a new window: {e}")),
        }
    }

    // ----- status polling ----------------------------------------------------

    fn poll_status(&mut self) {
        let bg = self.ui.background_result.lock().take();
        if let Some(r) = bg {
            self.ui.toast(r);
        }
        if let Some(n) = self.session.hid.take_notice() {
            self.ui.toast(n);
        }
        if let Some(n) = self.session.video.take_notice() {
            self.ui.toast(n);
        }
        let hid = self.session.hid.status();
        if hid.connection_serial != self.last_hid_serial {
            self.last_hid_serial = hid.connection_serial;
            if let Some(p) = &hid.port {
                if !self.args.demo && p.path != kvm_hid::discovery::MOCK_PATH {
                    // Remember the working device and baud rate.
                    self.settings.hid.device = Some(p.into());
                    self.settings.hid.baud = hid.baud;
                    self.mark_settings_dirty();
                }
            }
        }
        // Losing the controller ends capture (the target can no longer be
        // controlled, and the user must get their pointer back).
        if self.capture.active
            && matches!(hid.state, LinkState::Searching | LinkState::Disconnected)
        {
            self.release_capture("HID controller lost");
            self.ui
                .toast("HID controller disconnected — input released.".into());
        }
        let video = self.session.video.status();
        if video.open_serial != self.last_video_serial && video.state == VideoState::Streaming {
            self.last_video_serial = video.open_serial;
            if let Some(d) = &video.device {
                if !self.args.demo
                    && d.id != kvm_video::backend::MOCK_ID
                    && self.settings.video.device.as_ref() != Some(d)
                {
                    self.settings.video.device = Some(d.clone());
                    self.mark_settings_dirty();
                }
            }
            #[cfg(feature = "audio")]
            if self.settings.audio.enabled
                && self
                    .session
                    .audio
                    .as_ref()
                    .is_some_and(|a| !a.status().running)
            {
                self.session.restart_audio(&self.settings);
            }
        }
        self.ui.hid = hid;
        self.ui.video = video;
        #[cfg(feature = "audio")]
        {
            self.ui.audio = self
                .session
                .audio
                .as_ref()
                .map(|a| (a.status(), a.take_peak()));
        }
    }

    // ----- rendering ---------------------------------------------------------

    fn render(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        // Newest video frame, if any.
        if let Some(frame) = self.session.video.take_frame() {
            if let Some(g) = self.gfx.as_mut() {
                if g.upload(&frame) {
                    self.video_size = Some((frame.width, frame.height));
                    self.stats.displayed += 1;
                    self.stats.pipeline_latency = frame.captured_at.elapsed();
                    self.stats.fps_window.1 += 1;
                    if self.stats.startup_to_first_frame.is_none() {
                        let t = self.start.elapsed();
                        self.stats.startup_to_first_frame = Some(t);
                        log::info!(
                            "first video frame displayed {:.0} ms after start",
                            t.as_secs_f64() * 1000.0
                        );
                    }
                }
            }
            // Keep the last frame for screenshots; recycle the previous one.
            if let Some(old) = self.ui.last_frame.replace(frame) {
                self.session.video.recycle(old);
            }
        }
        let win = self.stats.fps_window.0.elapsed();
        if win >= Duration::from_secs(1) {
            self.stats.display_fps = self.stats.fps_window.1 as f32 / win.as_secs_f32();
            self.stats.fps_window = (Instant::now(), 0);
        }
        let video_ok = matches!(
            self.ui.video.state,
            VideoState::Streaming | VideoState::NoSignal | VideoState::Stalled
        );
        if !video_ok
            && self.gfx.as_ref().is_some_and(|g| g.has_video())
            && self.ui.video.mode.is_none()
        {
            if let Some(g) = self.gfx.as_mut() {
                g.clear_video();
            }
            self.video_size = None;
        }

        let Some(state) = self.egui_state.as_mut() else {
            return;
        };
        let raw = state.take_egui_input(&window);
        let ppp = self.egui_ctx.pixels_per_point();
        let mut actions = Vec::new();
        // Split borrows for the UI closure.
        let full = {
            let ctx = self.egui_ctx.clone();
            let mut view_ctx = ui::Frame {
                settings: &mut self.settings,
                ui: &mut self.ui,
                view: &mut self.view,
                capture_active: self.capture.active,
                capture_grab: self.capture.grab,
                keyboard_grab: self.capture.keyboard_grab,
                virtual_pointer: self.capture.virtual_pointer,
                fullscreen: self.fullscreen,
                demo: self.args.demo,
                stats: &self.stats,
                pointer: self.pointer,
                video_size: self.video_size,
                has_video: video_ok && self.video_size.is_some(),
                gpu: self.gfx.as_ref().map(|g| {
                    format!(
                        "{} ({:?}, {:?})",
                        g.adapter_info.name, g.adapter_info.backend, g.present_mode
                    )
                }),
                actions: &mut actions,
                viewport_out: None,
            };
            let out = ctx.run_ui(raw, |ui_root| ui::draw(ui_root, &mut view_ctx));
            let vp = view_ctx.viewport_out;
            (out, vp)
        };
        let (mut full_output, viewport) = full;
        state.handle_platform_output(&window, full_output.platform_output);
        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        // The video sits under egui's (transparent) central panel, so "over
        // egui" means over a window, popup or other floating layer, or egui
        // is busy with the pointer (dragging a slider...).
        self.egui_wants_pointer = self.pointer_over_ui();

        // Place the video inside the area egui left free.
        let ppp = if ppp > 0.0 { ppp as f64 } else { 1.0 };
        self.placement = match (viewport, self.video_size) {
            (Some(r), Some((fw, fh))) if video_ok => {
                let vp = Rect::new(
                    r.min.x as f64 * ppp,
                    r.min.y as f64 * ppp,
                    r.width() as f64 * ppp,
                    r.height() as f64 * ppp,
                );
                self.view.clamp();
                self.view.place(vp, fw, fh)
            }
            _ => None,
        };
        let video_rect = self.placement.map(|p| (p.frame_rect, p.visible_rect()));
        let v = &self.settings.video;
        let adjust = Adjust {
            brightness: v.brightness,
            contrast: v.contrast,
            saturation: v.saturation,
            gamma: v.gamma,
        };
        let bg = if self.egui_ctx.global_style().visuals.dark_mode {
            [0.02, 0.02, 0.025]
        } else {
            [0.08, 0.08, 0.09]
        };
        let smooth = self.settings.video.smooth_scaling;
        if let Some(g) = self.gfx.as_mut() {
            match g.render(
                video_rect,
                smooth,
                adjust,
                bg,
                &paint_jobs,
                std::mem::take(&mut full_output.textures_delta),
                full_output.pixels_per_point,
            ) {
                FrameOutcome::Retry => window.request_redraw(),
                FrameOutcome::Presented | FrameOutcome::Skipped => {}
            }
        }
        if self.stats.startup_to_window.is_none() {
            let t = self.start.elapsed();
            self.stats.startup_to_window = Some(t);
            log::info!(
                "first window frame presented {:.0} ms after start",
                t.as_secs_f64() * 1000.0
            );
        }
        for a in actions {
            self.pending_actions.push(a);
        }
        // Schedule egui's next repaint (animations, tooltips).
        if let Some(vo) = full_output.viewport_output.get(&egui::ViewportId::ROOT) {
            if vo.repaint_delay.is_zero() {
                window.request_redraw();
            } else if vo.repaint_delay < Duration::from_secs(5) {
                self.next_ui_repaint = Some(Instant::now() + vo.repaint_delay);
            }
        }
    }

    /// Is the pointer over a floating egui layer (window, menu, popup,
    /// toast) or is egui using it? The transparent central panel the video
    /// is drawn under does not count.
    fn pointer_over_ui(&self) -> bool {
        let over_floating = self.pointer.and_then(|(x, y)| {
            let ppp = self.egui_ctx.pixels_per_point().max(0.1);
            self.egui_ctx
                .layer_id_at(egui::pos2(x as f32 / ppp, y as f32 / ppp))
        });
        self.egui_ctx.egui_is_using_pointer()
            || over_floating.is_some_and(|l| l.order != egui::Order::Background)
    }

    fn apply_theme(&mut self, system: Option<winit::window::Theme>) {
        let dark = match self.settings.general.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system
                .map(|t| t == winit::window::Theme::Dark)
                .unwrap_or(true),
        };
        ui::apply_style(&self.egui_ctx, dark);
    }
}

#[cfg(target_os = "linux")]
fn is_x11(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    matches!(
        window.window_handle().map(|h| h.as_raw()),
        Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
    )
}

fn open_path(p: &std::path::Path) {
    let cmd = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(cmd).arg(p).spawn() {
        log::warn!("cannot open {}: {e}", p.display());
    }
}

fn window_icon() -> Option<winit::window::Icon> {
    let png = include_bytes!("../assets/icon-256.png");
    let dec = png::Decoder::new(std::io::Cursor::new(&png[..]));
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    winit::window::Icon::from_rgba(buf, info.width, info.height).ok()
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.request_redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = match &self.args.session {
            Some(s) => format!("{} — {s}", crate::APP_NAME),
            None => crate::APP_NAME.to_string(),
        };
        let title = if self.args.demo {
            format!("{title} (demo)")
        } else {
            title
        };
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(
                self.settings.window.width as f64,
                self.settings.window.height as f64,
            ))
            .with_min_inner_size(LogicalSize::new(480.0, 320.0))
            .with_maximized(self.settings.window.maximized)
            .with_window_icon(window_icon())
            .with_window_level(if self.settings.general.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("cannot create window: {e}");
                event_loop.exit();
                return;
            }
        };
        match Gfx::new(window.clone()) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                log::error!("{e}");
                self.gfx_error = Some(e);
                event_loop.exit();
                return;
            }
        }
        let max_tex = self
            .gfx
            .as_ref()
            .map(|g| g.device.limits().max_texture_dimension_2d as usize);
        self.egui_state = Some(egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            max_tex,
        ));
        ui::install_fonts(&self.egui_ctx);
        self.apply_theme(window.theme());
        self.window = Some(window.clone());
        window.request_redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Wake => {
                self.wake_pending.store(false, Ordering::Release);
                self.request_redraw();
            }
            UserEvent::HookKey(k) => {
                if self.capture.active {
                    self.send_key(k.code, k.down);
                }
            }
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if !self.capture.active {
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event {
            // On X11 a private XInput2 connection supplies relative motion
            // (winit's copies are duplicated while the pointer is grabbed).
            #[cfg(target_os = "linux")]
            let raw_thread = self.x11_raw.is_some();
            #[cfg(not(target_os = "linux"))]
            let raw_thread = false;
            match self.capture.mode {
                MouseMode::Relative => {
                    if !raw_thread {
                        self.session.hid.input(InputEvent::MoveRel {
                            dx: delta.0,
                            dy: delta.1,
                        });
                    }
                    if self.capture.grab == Grab::Confined {
                        // Keep the hidden pointer away from the edges; the
                        // deltas themselves come from raw input.
                        if let (Some(w), Some((x, y))) = (self.window.as_ref(), self.pointer) {
                            let s = w.inner_size();
                            let (mx, my) = (s.width as f64 * 0.25, s.height as f64 * 0.25);
                            if x < mx
                                || y < my
                                || x > s.width as f64 - mx
                                || y > s.height as f64 - my
                            {
                                self.recenter_pointer();
                            }
                        }
                    }
                }
                MouseMode::Absolute => {
                    if let (Some((x, y)), Some(p)) = (self.capture.virtual_pointer, self.placement)
                    {
                        let scale = self.window().map_or(1.0, |w| w.scale_factor());
                        let r = p.visible_rect();
                        let nx = (x + delta.0 * scale).clamp(r.x, r.x + r.w - 1.0);
                        let ny = (y + delta.1 * scale).clamp(r.y, r.y + r.h - 1.0);
                        self.capture.virtual_pointer = Some((nx, ny));
                        self.pointer_abs(nx, ny);
                        self.request_redraw(); // local cursor overlay
                    }
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        // Window management events first: they apply in every state.
        match &event {
            WindowEvent::CloseRequested => {
                self.release_capture("closing");
                event_loop.exit();
                return;
            }
            WindowEvent::Focused(false) => {
                // Never keep keys pressed on the target when we lose focus.
                if self.capture.active {
                    self.release_capture("focus lost");
                } else {
                    self.session.hid.input(InputEvent::ReleaseAll);
                }
            }
            WindowEvent::Resized(s) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.resize(s.width, s.height);
                }
                self.mark_settings_dirty();
            }
            WindowEvent::ThemeChanged(t) => self.apply_theme(Some(*t)),
            WindowEvent::RedrawRequested => {
                self.poll_status();
                self.render();
                let actions = std::mem::take(&mut self.pending_actions);
                for a in actions {
                    self.handle_action(a);
                }
                return;
            }
            WindowEvent::Occluded(false) => self.request_redraw(),
            _ => {}
        }

        if self.captured_window_event(&event) {
            return;
        }

        // Released: the UI gets the event first.
        let Some(window) = self.window.clone() else {
            return;
        };
        let response = match self.egui_state.as_mut() {
            Some(s) => s.on_window_event(&window, &event),
            None => return,
        };
        if response.repaint {
            window.request_redraw();
        }
        match &event {
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let pos = (position.x, position.y);
                self.pointer = Some(pos);
                // Absolute "hover" mode: follow the pointer without capturing.
                if self.settings.mouse.absolute_hover
                    && self.settings.mouse.mode == MouseMode::Absolute
                    && !self.egui_wants_pointer
                    && self
                        .placement
                        .is_some_and(|p| p.to_normalized(pos.0, pos.1).is_some())
                    && self.ui.hid.is_connected()
                {
                    self.pointer_abs(pos.0, pos.1);
                }
                if self.fullscreen && self.settings.general.autohide_toolbar_fullscreen {
                    let near_top = position.y < 8.0 * window.scale_factor();
                    if near_top != self.ui.reveal_toolbar {
                        self.ui.reveal_toolbar = near_top
                            || self.ui.reveal_toolbar && position.y < 60.0 * window.scale_factor();
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => self.pointer = None,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                self.egui_wants_pointer = self.pointer_over_ui();
                let over_video = self
                    .pointer
                    .and_then(|(x, y)| self.placement.and_then(|p| p.to_normalized(x, y)))
                    .is_some();
                if over_video && !self.egui_wants_pointer && *button == MouseButton::Left {
                    let absolute = self.settings.mouse.mode == MouseMode::Absolute;
                    self.start_capture();
                    if self.capture.active && absolute {
                        // Direct manipulation: the click lands on the target.
                        if let Some((x, y)) = self.pointer {
                            self.pointer_abs(x, y);
                        }
                        self.session.hid.input(InputEvent::Button {
                            button: HidButton::Left,
                            down: true,
                        });
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !self.pointer_over_ui() => {
                let over_video = self
                    .pointer
                    .and_then(|(x, y)| self.placement.and_then(|p| p.to_normalized(x, y)))
                    .is_some();
                let primary = if cfg!(target_os = "macos") {
                    self.modifiers.super_key()
                } else {
                    self.modifiers.control_key()
                };
                if over_video && primary {
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, y) => *y as f64,
                        MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                    };
                    self.zoom(1.1f64.powf(dy));
                    window.request_redraw();
                } else if over_video && self.view.zoom > 1.0 {
                    let (dx, dy) = match delta {
                        MouseScrollDelta::LineDelta(x, y) => (*x as f64 * 40.0, *y as f64 * 40.0),
                        MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
                    };
                    if let (Some(p), Some((fw, fh))) = (self.placement, self.video_size) {
                        coords::pan_by(&mut self.view, p.viewport, fw, fh, dx, dy);
                        window.request_redraw();
                    }
                } else if over_video
                    && self.settings.mouse.absolute_hover
                    && self.ui.hid.is_connected()
                {
                    let scale = window.scale_factor();
                    self.session
                        .hid
                        .input(InputEvent::Scroll(Self::scroll_input(*delta, scale)));
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } if !response.consumed && !self.egui_ctx.egui_wants_keyboard_input() => {
                self.local_shortcut(event_loop, *code);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(t) = self.exit_at {
            if now >= t {
                event_loop.exit();
                return;
            }
        }
        // Escape held long enough releases capture.
        if self.capture.active {
            if let Some(FilterAction::Release) = self.filter.tick(now) {
                self.release_capture("held Escape");
            }
        }
        if let Some(t) = self.settings_dirty {
            if now.duration_since(t) > Duration::from_secs(2) {
                self.save_settings();
            }
        }
        // Refresh status displays periodically even without events.
        if now.duration_since(self.last_status_poll) >= Duration::from_secs(1) {
            self.last_status_poll = now;
            self.request_redraw();
        }
        let mut next = self.last_status_poll + Duration::from_secs(1);
        if let Some(d) = self.filter.next_deadline() {
            next = next.min(d);
        }
        if let Some(t) = self.next_ui_repaint.take() {
            if t <= now {
                self.request_redraw();
            } else {
                next = next.min(t);
                self.next_ui_repaint = Some(t);
            }
        }
        if let Some(t) = self.settings_dirty {
            next = next.min(t + Duration::from_secs(2));
        }
        if let Some(t) = self.exit_at {
            next = next.min(t);
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(w) = self.window.clone() {
            self.kb_grab.release(&w);
        }
        self.save_settings();
        let demo = self.session.demo.clone();
        self.session.shutdown();
        if let (Some(path), Some(m)) = (&self.args.demo_report, demo) {
            let t = m.target();
            let report = format!(
                "typed={:?}\ncursor_x={:.1}\ncursor_y={:.1}\nbuttons={}\nmodifiers={}\nkeys={:?}\nclicks={}\nscroll={}\ncaps_lock={}\n",
                t.typed, t.cursor.0, t.cursor.1, t.buttons, t.modifiers, t.keys, t.clicks, t.scroll_total, t.caps_lock
            );
            if let Err(e) = std::fs::write(path, report) {
                log::warn!("cannot write demo report: {e}");
            }
        }
        if let Some(e) = &self.gfx_error {
            eprintln!("{e}");
        }
        log::info!("exited cleanly");
    }
}
