//! The HID worker thread: owns the serial link, discovers and reconnects
//! to the controller, coalesces input, and guarantees that nothing stays
//! pressed on the target.
//!
//! Input ordering is preserved except that *consecutive* pointer motion is
//! merged: a burst of 1000 Hz mouse events becomes one packet per link
//! round trip, so latency stays bounded by a single packet regardless of the
//! baud rate.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use kvm_core::ch9329::{self, AcpiKey, ChipConfig, ChipInfo, MediaKey, Parser, Status};
use kvm_core::hid::{HidReport, HidState, MouseButton, MouseMode};
use kvm_core::identity::{best_match, SerialDeviceRef, SerialPortDesc};
use kvm_core::keys::{usage as u, Usage};
use kvm_core::layout::Layout;
use kvm_core::macros::Step;
use kvm_core::pointer::{RelAccumulator, ScrollAccumulator, ScrollInput};
use parking_lot::Mutex;

use crate::discovery::{self, MOCK_PATH};
use crate::mock::MockHandle;
use crate::transport::{SerialTransport, Transport};

#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    Key {
        usage: Usage,
        down: bool,
    },
    Button {
        button: MouseButton,
        down: bool,
    },
    MoveAbs {
        x: u16,
        y: u16,
    },
    MoveRel {
        dx: f64,
        dy: f64,
    },
    Scroll(ScrollInput),
    Media {
        key: MediaKey,
        down: bool,
    },
    Acpi(AcpiKey),
    /// Release every key and button on the target.
    ReleaseAll,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HidOptions {
    pub preferred: Option<SerialDeviceRef>,
    pub baud: u32,
    pub auto_baud: bool,
    pub address: u8,
    pub auto_connect: bool,
    pub mouse_mode: MouseMode,
    pub sensitivity: f64,
    pub scroll_sensitivity: f64,
    pub scroll_pixels_per_detent: f64,
    pub invert_scroll: bool,
    pub horizontal_as_shift_wheel: bool,
    pub side_buttons_as_navigation: bool,
}

impl Default for HidOptions {
    fn default() -> Self {
        Self {
            preferred: None,
            baud: 9600,
            auto_baud: true,
            address: 0,
            auto_connect: true,
            mouse_mode: MouseMode::Absolute,
            sensitivity: 1.0,
            scroll_sensitivity: 1.0,
            scroll_pixels_per_detent: 40.0,
            invert_scroll: false,
            horizontal_as_shift_wheel: true,
            side_buttons_as_navigation: true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Control {
    /// Connect to this port now (manual selection).
    Connect(SerialDeviceRef),
    /// Close the link and stop auto-connecting until `Connect`/`Rescan`.
    Disconnect,
    Rescan,
    SetOptions(HidOptions),
    RunSteps {
        label: String,
        steps: Vec<Step>,
        layout: Layout,
        char_delay_ms: u64,
    },
    CancelJob,
    ReadChipConfig,
    /// Write a KVM-ready configuration with this baud rate.
    ConfigureBaud(u32),
    FactoryReset,
    Shutdown,
}

enum Msg {
    Input(InputEvent),
    Control(Control),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LinkState {
    #[default]
    Searching,
    Connecting(String),
    Connected,
    /// Port open but the CH9329 does not answer (often: target powered off,
    /// which also powers down integrated cables).
    NotResponding,
    /// Stopped by the user.
    Disconnected,
}

#[derive(Debug, Clone, Default)]
pub struct HidStats {
    pub packets: u64,
    pub errors: u64,
    pub timeouts: u64,
    pub dropped_inputs: u64,
    pub last_rtt: Duration,
    pub avg_rtt: Duration,
    pub bad_checksums: u64,
}

#[derive(Debug, Clone)]
pub struct JobProgress {
    pub label: String,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Default)]
pub struct HidStatus {
    pub state: LinkState,
    pub port: Option<SerialPortDesc>,
    pub baud: u32,
    pub chip: Option<ChipInfo>,
    pub chip_config: Option<ChipConfig>,
    pub simulated: bool,
    pub ports: Vec<SerialPortDesc>,
    pub stats: HidStats,
    pub job: Option<JobProgress>,
    pub last_error: Option<String>,
    /// One-shot informational message for the UI (taken by the reader).
    pub notice: Option<String>,
    /// Increments every time a new connection is established.
    pub connection_serial: u64,
    /// Ports that never answered and are no longer probed automatically
    /// (until they are re-plugged or the user rescans).
    pub ignored_ports: Vec<String>,
}

impl HidStatus {
    pub fn is_connected(&self) -> bool {
        self.state == LinkState::Connected
    }
    pub fn summary(&self) -> String {
        match &self.state {
            LinkState::Searching => "Searching for HID controller…".into(),
            LinkState::Connecting(p) => format!("Connecting to {p}…"),
            LinkState::Connected => match self.chip {
                Some(c) if !c.target_connected => {
                    "Controller ready — target USB not connected".into()
                }
                _ => "Connected".into(),
            },
            LinkState::NotResponding => "Controller not responding (target off?)".into(),
            LinkState::Disconnected => "Disconnected".into(),
        }
    }
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// A cloneable, thread-safe way to send input to the worker (used by
/// platform raw-input threads).
#[derive(Clone)]
pub struct InputSender(Sender<Msg>);

impl InputSender {
    pub fn send(&self, e: InputEvent) {
        let _ = self.0.send(Msg::Input(e));
    }
}

/// Handle owned by the UI.
pub struct HidController {
    tx: Sender<Msg>,
    status: Arc<Mutex<HidStatus>>,
    thread: Option<JoinHandle<()>>,
}

impl HidController {
    pub fn spawn(opts: HidOptions, mock: Option<MockHandle>, notify: Notify) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let status = Arc::new(Mutex::new(HidStatus {
            baud: opts.baud,
            simulated: mock.is_some(),
            ..Default::default()
        }));
        let st = status.clone();
        let thread = std::thread::Builder::new()
            .name("hid-worker".into())
            .spawn(move || Worker::new(opts, mock, rx, st, notify).run())
            .expect("spawn hid worker");
        Self {
            tx,
            status,
            thread: Some(thread),
        }
    }

    pub fn input(&self, e: InputEvent) {
        let _ = self.tx.send(Msg::Input(e));
    }

    pub fn control(&self, c: Control) {
        let _ = self.tx.send(Msg::Control(c));
    }

    pub fn input_sender(&self) -> InputSender {
        InputSender(self.tx.clone())
    }

    pub fn status(&self) -> HidStatus {
        self.status.lock().clone()
    }

    pub fn take_notice(&self) -> Option<String> {
        self.status.lock().notice.take()
    }

    /// Release everything on the target and stop the worker, waiting up to
    /// `timeout` so the release reports actually reach the wire.
    pub fn shutdown(&mut self, timeout: Duration) {
        let _ = self.tx.send(Msg::Input(InputEvent::ReleaseAll));
        let _ = self.tx.send(Msg::Control(Control::Shutdown));
        if let Some(t) = self.thread.take() {
            let deadline = Instant::now() + timeout;
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

impl Drop for HidController {
    fn drop(&mut self) {
        self.shutdown(Duration::from_millis(500));
    }
}

struct Link {
    t: Box<dyn Transport>,
    parser: Parser,
    desc: SerialPortDesc,
    consecutive_timeouts: u32,
    responsive: bool,
    last_io: Instant,
    last_info: Instant,
}

#[derive(Debug)]
enum Op {
    Down(Usage),
    Up(Usage),
    /// Press modifiers + key in one report, then release in one report.
    Char {
        mods: Vec<Usage>,
        key: Usage,
    },
    Media(MediaKey, bool),
    Wait(u64),
    ReleaseKeys,
}

struct Job {
    label: String,
    ops: VecDeque<Op>,
    total: usize,
    next_at: Instant,
}

enum SendErr {
    /// The link is gone (I/O error).
    Fatal(String),
}

struct Worker {
    opts: HidOptions,
    mock: Option<MockHandle>,
    rx: Receiver<Msg>,
    status: Arc<Mutex<HidStatus>>,
    notify: Notify,
    state: HidState,
    rel: RelAccumulator,
    scroll: ScrollAccumulator,
    abs_dirty: bool,
    /// Buttons may be held on the absolute / relative pointer interface.
    /// Releasing the *other* interface needs a report on it, and an absolute
    /// report always carries a position, so it is only sent when needed
    /// (otherwise the target cursor would jump).
    abs_buttons_held: bool,
    rel_buttons_held: bool,
    link: Option<Link>,
    job: Option<Job>,
    user_disconnected: bool,
    next_scan: Instant,
    /// Ports that did not answer a probe: path -> retry time.
    probe_backoff: HashMap<String, Instant>,
    /// Failed probes per port. Unknown ports stop being probed after a few
    /// failures (opening a serial port toggles DTR, which resets boards such
    /// as Arduino clones that use the same CH340 bridge). The remembered
    /// controller keeps being probed (it may just be unpowered).
    probe_failures: HashMap<String, u32>,
    shutdown: bool,
}

const HEALTH_INTERVAL: Duration = Duration::from_millis(1000);
const MAX_AUTO_PROBES: u32 = 3;
const SCAN_INTERVAL: Duration = Duration::from_millis(1000);

impl Worker {
    fn new(
        opts: HidOptions,
        mock: Option<MockHandle>,
        rx: Receiver<Msg>,
        status: Arc<Mutex<HidStatus>>,
        notify: Notify,
    ) -> Self {
        let mut w = Self {
            rel: RelAccumulator::new(opts.sensitivity),
            scroll: ScrollAccumulator::default(),
            opts,
            mock,
            rx,
            status,
            notify,
            state: HidState::new(),
            abs_dirty: false,
            abs_buttons_held: false,
            rel_buttons_held: false,
            link: None,
            job: None,
            user_disconnected: false,
            next_scan: Instant::now(),
            probe_backoff: HashMap::new(),
            probe_failures: HashMap::new(),
            shutdown: false,
        };
        w.apply_pointer_opts();
        w
    }

    fn apply_pointer_opts(&mut self) {
        self.rel.sensitivity = self.opts.sensitivity;
        self.scroll.sensitivity = self.opts.scroll_sensitivity;
        self.scroll.pixels_per_detent = self.opts.scroll_pixels_per_detent;
        self.scroll.invert = self.opts.invert_scroll;
    }

    fn set_status(&self, f: impl FnOnce(&mut HidStatus)) {
        f(&mut self.status.lock());
        (self.notify)();
    }

    fn run(mut self) {
        while !self.shutdown {
            if self.link.is_some() {
                self.session_iteration();
            } else {
                self.discovery_iteration();
            }
        }
        // Leave the target clean.
        if self.link.is_some() {
            let _ = self.release_all();
        }
        log::info!("hid worker stopped");
    }

    // ----- discovery ---------------------------------------------------

    fn discovery_iteration(&mut self) {
        let wait = self.next_scan.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(wait) {
            Ok(m) => {
                self.handle_offline(m);
                for m in self.rx.try_iter().take(1024).collect::<Vec<_>>() {
                    self.handle_offline(m);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                self.shutdown = true;
                return;
            }
        }
        if self.shutdown || Instant::now() < self.next_scan {
            return;
        }
        self.next_scan = Instant::now() + SCAN_INTERVAL;
        let mut ports = discovery::list_ports();
        if self.mock.is_some() {
            ports.insert(
                0,
                SerialPortDesc {
                    path: MOCK_PATH.into(),
                    usb: None,
                    location: None,
                },
            );
        }
        let changed = self.status.lock().ports != ports;
        if changed {
            // Forget backoff for ports that disappeared (re-plug = fresh try).
            self.probe_backoff
                .retain(|p, _| ports.iter().any(|d| &d.path == p));
            self.probe_failures
                .retain(|p, _| ports.iter().any(|d| &d.path == p));
            self.set_status(|s| s.ports = ports.clone());
        }
        if self.user_disconnected {
            return;
        }
        self.try_connect(&ports, None);
    }

    fn handle_offline(&mut self, m: Msg) {
        match m {
            Msg::Input(_) => self.status.lock().stats.dropped_inputs += 1,
            Msg::Control(c) => self.control(c),
        }
    }

    fn candidates(
        &self,
        ports: &[SerialPortDesc],
        forced: Option<&SerialDeviceRef>,
    ) -> Vec<SerialPortDesc> {
        if let Some(f) = forced {
            return best_match(f, ports).cloned().into_iter().collect();
        }
        let mut out = Vec::new();
        if let Some(pref) = &self.opts.preferred {
            if let Some(p) = best_match(pref, ports) {
                out.push(p.clone());
            }
        }
        if self.opts.auto_connect {
            for p in ports {
                let gave_up =
                    self.probe_failures.get(&p.path).copied().unwrap_or(0) >= MAX_AUTO_PROBES;
                let auto = (p.path == MOCK_PATH || p.kvm_likelihood() >= 80) && !gave_up;
                if auto && !out.iter().any(|o| o.path == p.path) {
                    out.push(p.clone());
                }
            }
        }
        let now = Instant::now();
        out.retain(|p| {
            forced.is_some() || self.probe_backoff.get(&p.path).is_none_or(|t| *t <= now)
        });
        out
    }

    fn open(&self, desc: &SerialPortDesc, baud: u32) -> std::io::Result<Box<dyn Transport>> {
        if desc.path == MOCK_PATH {
            if let Some(m) = &self.mock {
                return Ok(Box::new(m.transport(baud)));
            }
        }
        Ok(Box::new(SerialTransport::open(&desc.path, baud)?))
    }

    fn try_connect(&mut self, ports: &[SerialPortDesc], forced: Option<&SerialDeviceRef>) {
        for desc in self.candidates(ports, forced) {
            self.set_status(|s| s.state = LinkState::Connecting(desc.path.clone()));
            let bauds = discovery::baud_candidates(self.opts.baud, self.opts.auto_baud);
            let mut t = match self.open(&desc, bauds[0]) {
                Ok(t) => t,
                Err(e) => {
                    log::info!("cannot open {}: {e}", desc.path);
                    let msg = if e.kind() == std::io::ErrorKind::PermissionDenied {
                        permission_hint(&desc.path)
                    } else {
                        format!("Cannot open {}: {e}", desc.path)
                    };
                    self.set_status(|s| s.last_error = Some(msg));
                    self.probe_backoff
                        .insert(desc.path.clone(), Instant::now() + Duration::from_secs(5));
                    continue;
                }
            };
            match discovery::detect_baud(t.as_mut(), self.opts.address, &bauds) {
                Ok(Some((baud, info))) => {
                    log::info!(
                        "CH9329 found on {} at {baud} baud ({})",
                        desc.path,
                        info.version_string()
                    );
                    self.opts.baud = baud;
                    self.probe_backoff.remove(&desc.path);
                    self.probe_failures.remove(&desc.path);
                    let config = discovery::get_config(t.as_mut(), self.opts.address)
                        .ok()
                        .flatten();
                    self.link = Some(Link {
                        t,
                        parser: Parser::new(),
                        desc: desc.clone(),
                        consecutive_timeouts: 0,
                        responsive: true,
                        last_io: Instant::now(),
                        last_info: Instant::now(),
                    });
                    self.set_status(|s| {
                        s.state = LinkState::Connected;
                        s.port = Some(desc.clone());
                        s.baud = baud;
                        s.chip = Some(info);
                        s.chip_config = config;
                        s.last_error = None;
                        s.connection_serial += 1;
                    });
                    // Whatever the target believed before, start clean.
                    if let Err(SendErr::Fatal(e)) = self.release_all() {
                        self.drop_link(&e);
                    }
                    return;
                }
                Ok(None) => {
                    log::info!("no CH9329 answer on {}", desc.path);
                    let n = self.probe_failures.entry(desc.path.clone()).or_insert(0);
                    *n += 1;
                    if *n == MAX_AUTO_PROBES {
                        let path = desc.path.clone();
                        self.set_status(|s| s.ignored_ports.push(path));
                    }
                    let is_pref = self
                        .opts
                        .preferred
                        .as_ref()
                        .is_some_and(|p| p.match_score(&desc) > 0);
                    self.probe_backoff.insert(
                        desc.path.clone(),
                        Instant::now()
                            + if is_pref {
                                Duration::from_secs(2)
                            } else {
                                Duration::from_secs(5)
                            },
                    );
                    if forced.is_some() || is_pref {
                        self.set_status(|s| {
                            s.last_error = Some(format!(
                                "No CH9329 reply on {} (tried {} baud). Check the cable, that the target is powered, and the baud rate.",
                                desc.path,
                                bauds.iter().map(|b| b.to_string()).collect::<Vec<_>>().join("/")
                            ))
                        });
                    }
                }
                Err(e) => {
                    log::info!("probe error on {}: {e}", desc.path);
                    self.probe_backoff
                        .insert(desc.path.clone(), Instant::now() + Duration::from_secs(3));
                }
            }
        }
        self.set_status(|s| {
            if !matches!(s.state, LinkState::Connected) {
                s.state = LinkState::Searching;
            }
        });
    }

    fn drop_link(&mut self, reason: &str) {
        log::warn!("HID link lost: {reason}");
        self.link = None;
        self.job = None;
        self.state = HidState::new();
        self.abs_buttons_held = false;
        self.rel_buttons_held = false;
        self.rel.clear();
        self.scroll.clear();
        self.next_scan = Instant::now() + Duration::from_millis(300);
        self.set_status(|s| {
            s.state = LinkState::Searching;
            s.port = None;
            s.chip = None;
            s.job = None;
            s.last_error = Some(format!("Connection lost: {reason}"));
        });
    }

    // ----- connected session -------------------------------------------

    fn session_iteration(&mut self) {
        let now = Instant::now();
        let mut deadline = now + HEALTH_INTERVAL;
        if let Some(j) = &self.job {
            deadline = deadline.min(j.next_at);
        }
        let first = match self.rx.recv_deadline(deadline) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.shutdown = true;
                return;
            }
        };
        let mut batch: Vec<Msg> = first.into_iter().collect();
        batch.extend(self.rx.try_iter().take(2048));
        let responsive = self.link.as_ref().is_some_and(|l| l.responsive);
        let mut result = Ok(());
        for m in batch {
            match m {
                Msg::Control(c) => {
                    if let Err(e) = self.flush_motion() {
                        result = Err(e);
                        break;
                    }
                    self.control(c);
                    if self.link.is_none() || self.shutdown {
                        return;
                    }
                }
                Msg::Input(e) if responsive => {
                    if let Err(e) = self.input(e) {
                        result = Err(e);
                        break;
                    }
                }
                Msg::Input(_) => self.status.lock().stats.dropped_inputs += 1,
            }
        }
        if result.is_ok() {
            result = self.flush_motion();
        }
        if result.is_ok() {
            result = self.run_job();
        }
        if result.is_ok() {
            result = self.health_check();
        }
        if let Err(SendErr::Fatal(e)) = result {
            self.drop_link(&e);
        }
    }

    fn input(&mut self, e: InputEvent) -> Result<(), SendErr> {
        match e {
            InputEvent::MoveAbs { x, y } => {
                self.state.set_abs(x, y);
                self.abs_dirty = true;
                Ok(())
            }
            InputEvent::MoveRel { dx, dy } => {
                self.rel.add(dx, dy);
                Ok(())
            }
            InputEvent::Scroll(s) => {
                self.scroll.add(s);
                Ok(())
            }
            other => {
                self.flush_motion()?;
                match other {
                    InputEvent::Key { usage, down } => {
                        let r = if down {
                            self.state.key_down(usage)
                        } else {
                            self.state.key_up(usage)
                        };
                        self.send_opt(r)
                    }
                    InputEvent::Button { button, down } => match button {
                        MouseButton::Back | MouseButton::Forward => {
                            if down && self.opts.side_buttons_as_navigation {
                                let arrow = if button == MouseButton::Back {
                                    u::ARROW_LEFT
                                } else {
                                    u::ARROW_RIGHT
                                };
                                self.tap_combo(&[u::LEFT_ALT], arrow)
                            } else {
                                Ok(())
                            }
                        }
                        b => {
                            if self.state.button(b, down).is_some() {
                                self.send(self.state.mouse_report(self.opts.mouse_mode))
                            } else {
                                Ok(())
                            }
                        }
                    },
                    InputEvent::Media { key, down } => {
                        let r = self.state.media_key(key.bit(), down);
                        self.send_opt(r)
                    }
                    InputEvent::Acpi(k) => {
                        self.send(HidReport::Acpi { bits: k.bit() })?;
                        self.send(HidReport::Acpi { bits: 0 })
                    }
                    InputEvent::ReleaseAll => {
                        self.job = None;
                        self.set_status(|s| s.job = None);
                        self.release_all()
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    /// Send pending motion and scrolling.
    fn flush_motion(&mut self) -> Result<(), SendErr> {
        if self.link.is_none() {
            return Ok(());
        }
        let v = self.scroll.take_vertical();
        let h = if self.opts.horizontal_as_shift_wheel {
            self.scroll.take_horizontal()
        } else {
            let _ = self.scroll.take_horizontal();
            0
        };
        match self.opts.mouse_mode {
            MouseMode::Absolute => {
                // Relative deltas can arrive in absolute mode only from a
                // stale event; drop them.
                self.rel.clear();
                if self.abs_dirty || v != 0 {
                    self.abs_dirty = false;
                    self.send(self.state.abs_report(v))?;
                }
            }
            MouseMode::Relative => {
                self.abs_dirty = false;
                let mut wheel = v;
                while let Some((dx, dy)) = self.rel.take_step() {
                    self.send(self.state.rel_report(dx, dy, wheel))?;
                    wheel = 0;
                }
                if wheel != 0 {
                    self.send(self.state.rel_report(0, 0, wheel))?;
                }
            }
        }
        if h != 0 {
            // No horizontal wheel on the chip: Shift+wheel scrolls
            // horizontally on Windows, Linux and macOS.
            let had_shift =
                self.state.modifiers() & (ch9329::modbits::LSHIFT | ch9329::modbits::RSHIFT) != 0;
            if !had_shift {
                let r = self.state.key_down(u::LEFT_SHIFT);
                self.send_opt(r)?;
            }
            let wheel = h.saturating_neg();
            let r = match self.opts.mouse_mode {
                MouseMode::Absolute => self.state.abs_report(wheel),
                MouseMode::Relative => self.state.rel_report(0, 0, wheel),
            };
            self.send(r)?;
            if !had_shift {
                let r = self.state.key_up(u::LEFT_SHIFT);
                self.send_opt(r)?;
            }
        }
        Ok(())
    }

    fn tap_combo(&mut self, mods: &[Usage], key: Usage) -> Result<(), SendErr> {
        let mut last = None;
        for &m in mods {
            last = self.state.key_down(m).or(last);
        }
        last = self.state.key_down(key).or(last);
        self.send_opt(last)?;
        let mut last = self.state.key_up(key);
        for &m in mods.iter().rev() {
            last = self.state.key_up(m).or(last);
        }
        self.send_opt(last)
    }

    fn release_all(&mut self) -> Result<(), SendErr> {
        self.rel.clear();
        self.scroll.clear();
        self.abs_dirty = false;
        let mode = self.opts.mouse_mode;
        let reports = self.state.release_all(mode);
        for r in reports {
            self.send(r)?;
        }
        // Buttons may also be held on the *other* pointing interface of the
        // composite device (absolute vs relative).
        match mode {
            MouseMode::Absolute if self.rel_buttons_held => {
                self.send(self.state.rel_report(0, 0, 0))?
            }
            MouseMode::Relative if self.abs_buttons_held => self.send(self.state.abs_report(0))?,
            _ => {}
        }
        Ok(())
    }

    fn send_opt(&mut self, r: Option<HidReport>) -> Result<(), SendErr> {
        match r {
            Some(r) => self.send(r),
            None => Ok(()),
        }
    }

    fn send(&mut self, r: HidReport) -> Result<(), SendErr> {
        let addr = self.opts.address;
        let Some(link) = self.link.as_mut() else {
            return Ok(());
        };
        if !link.responsive {
            return Ok(());
        }
        match r {
            HidReport::MouseAbs { buttons, .. } => self.abs_buttons_held = buttons != 0,
            HidReport::MouseRel { buttons, .. } => self.rel_buttons_held = buttons != 0,
            _ => {}
        }
        let frame = r.to_ch9329(addr);
        let start = Instant::now();
        link.t
            .write_all(frame.as_bytes())
            .map_err(|e| SendErr::Fatal(e.to_string()))?;
        let timeout = discovery::reply_timeout(link.t.baud(), frame.as_bytes().len(), 7);
        let reply = discovery::read_reply(link.t.as_mut(), &mut link.parser, frame.cmd(), timeout)
            .map_err(|e| SendErr::Fatal(e.to_string()))?;
        link.last_io = Instant::now();
        let rtt = start.elapsed();
        let bad = link.parser.bad_checksums;
        let mut st = self.status.lock();
        st.stats.packets += 1;
        st.stats.bad_checksums = bad;
        match reply {
            Some(rep) => {
                link.consecutive_timeouts = 0;
                st.stats.last_rtt = rtt;
                st.stats.avg_rtt = if st.stats.avg_rtt.is_zero() {
                    rtt
                } else {
                    (st.stats.avg_rtt * 7 + rtt) / 8
                };
                let status = rep.status();
                if status != Status::Success {
                    st.stats.errors += 1;
                    st.last_error = Some(format!("Controller error: {status}"));
                    log::debug!("ch9329 error reply {status} for {:?}", r);
                }
            }
            None => {
                st.stats.timeouts += 1;
                link.consecutive_timeouts += 1;
                if link.consecutive_timeouts >= 3 {
                    link.responsive = false;
                    st.state = LinkState::NotResponding;
                    drop(st);
                    (self.notify)();
                    log::warn!("CH9329 stopped responding");
                }
            }
        }
        Ok(())
    }

    fn health_check(&mut self) -> Result<(), SendErr> {
        let addr = self.opts.address;
        let Some(link) = self.link.as_mut() else {
            return Ok(());
        };
        let now = Instant::now();
        let idle = now.duration_since(link.last_io) >= HEALTH_INTERVAL;
        let due = now.duration_since(link.last_info) >= HEALTH_INTERVAL;
        if !(due && (idle || !link.responsive)) {
            return Ok(());
        }
        link.last_info = now;
        let info = discovery::get_info(link.t.as_mut(), addr)
            .map_err(|e| SendErr::Fatal(e.to_string()))?;
        link.last_io = Instant::now();
        let was_responsive = link.responsive;
        match info {
            Some(info) => {
                link.responsive = true;
                link.consecutive_timeouts = 0;
                let prev = self.status.lock().chip;
                if !was_responsive
                    || prev != Some(info)
                    || self.status.lock().state != LinkState::Connected
                {
                    self.set_status(|s| {
                        s.chip = Some(info);
                        s.state = LinkState::Connected;
                    });
                }
                if !was_responsive {
                    log::info!("CH9329 responding again");
                    self.release_all()?;
                }
            }
            None => {
                link.responsive = false;
                if was_responsive || self.status.lock().state != LinkState::NotResponding {
                    self.set_status(|s| s.state = LinkState::NotResponding);
                }
            }
        }
        Ok(())
    }

    // ----- jobs (macros, typing) ---------------------------------------

    fn start_job(&mut self, label: String, steps: Vec<Step>, layout: Layout, delay: u64) {
        let mut ops = VecDeque::new();
        let mut unsupported = Vec::new();
        for s in steps {
            match s {
                Step::Tap(c) => push_chord(&mut ops, c.modifiers, &c.keys),
                Step::Repeat(n, c) => {
                    for _ in 0..n {
                        push_chord(&mut ops, c.modifiers, &c.keys);
                    }
                }
                Step::Wait(ms) => ops.push_back(Op::Wait(ms)),
                Step::Text(t) => {
                    let (strokes, bad) = layout.text_to_strokes(&t);
                    unsupported.extend(bad);
                    for st in strokes {
                        let mods = (0..8)
                            .filter(|b| st.modifiers & (1 << b) != 0)
                            .map(|b| 0xE0 + b)
                            .collect();
                        ops.push_back(Op::Char {
                            mods,
                            key: st.usage,
                        });
                        if delay > 0 {
                            ops.push_back(Op::Wait(delay));
                        }
                    }
                }
                Step::Hold(k) => ops.push_back(Op::Down(k)),
                Step::Release(k) => ops.push_back(Op::Up(k)),
                Step::ReleaseAll => ops.push_back(Op::ReleaseKeys),
                Step::Media(m) => {
                    ops.push_back(Op::Media(m, true));
                    ops.push_back(Op::Media(m, false));
                }
            }
        }
        if !unsupported.is_empty() {
            let list: String = unsupported.iter().take(10).collect();
            self.set_status(|s| {
                s.notice = Some(format!(
                    "{} character(s) cannot be typed with the {} layout and were skipped: {list}",
                    unsupported.len(),
                    layout.label()
                ))
            });
        }
        let total = ops.len();
        self.job = Some(Job {
            label: label.clone(),
            ops,
            total,
            next_at: Instant::now(),
        });
        self.set_status(|s| {
            s.job = Some(JobProgress {
                label,
                done: 0,
                total,
            })
        });
    }

    fn run_job(&mut self) -> Result<(), SendErr> {
        let mut last_progress = Instant::now();
        loop {
            let Some(job) = self.job.as_mut() else {
                return Ok(());
            };
            if Instant::now() < job.next_at {
                return Ok(());
            }
            let Some(op) = job.ops.pop_front() else {
                self.job = None;
                // Never leave job keys behind.
                let r = self.state.set_modifiers(0);
                self.send_opt(r)?;
                for k in self.state.keys() {
                    if k != 0 {
                        let r = self.state.key_up(k);
                        self.send_opt(r)?;
                    }
                }
                self.set_status(|s| s.job = None);
                return Ok(());
            };
            let done = job.total - job.ops.len();
            match op {
                Op::Wait(ms) => {
                    job.next_at = Instant::now() + Duration::from_millis(ms);
                }
                Op::Down(k) => {
                    let r = self.state.key_down(k);
                    self.send_opt(r)?;
                }
                Op::Up(k) => {
                    let r = self.state.key_up(k);
                    self.send_opt(r)?;
                }
                Op::Char { mods, key } => {
                    // Release a held key first so repeated characters register.
                    if self.state.keys().contains(&key) {
                        let r = self.state.key_up(key);
                        self.send_opt(r)?;
                    }
                    let mut added = Vec::new();
                    for m in &mods {
                        if self.state.key_down(*m).is_some() {
                            added.push(*m);
                        }
                    }
                    let r = self.state.key_down(key);
                    let report = r.unwrap_or(HidReport::Keyboard {
                        modifiers: self.state.modifiers(),
                        keys: self.state.keys(),
                    });
                    self.send(report)?;
                    let mut r = self.state.key_up(key);
                    for m in added.iter().rev() {
                        r = self.state.key_up(*m).or(r);
                    }
                    self.send_opt(r)?;
                }
                Op::Media(m, down) => {
                    let r = self.state.media_key(m.bit(), down);
                    self.send_opt(r)?;
                }
                Op::ReleaseKeys => {
                    self.send(HidReport::Keyboard {
                        modifiers: 0,
                        keys: [0; 6],
                    })?;
                    for k in self.state.keys() {
                        self.state.key_up(k);
                    }
                    self.state.set_modifiers(0);
                }
            }
            // Keep live input responsive during long jobs: yield to the
            // main loop regularly, and publish progress.
            if last_progress.elapsed() > Duration::from_millis(100) || !self.rx.is_empty() {
                if let Some(job) = &self.job {
                    let label = job.label.clone();
                    let total = job.total;
                    self.set_status(|s| s.job = Some(JobProgress { label, done, total }));
                }
                last_progress = Instant::now();
                if !self.rx.is_empty() {
                    return Ok(());
                }
            }
        }
    }

    // ----- control -----------------------------------------------------

    fn control(&mut self, c: Control) {
        match c {
            Control::Shutdown => self.shutdown = true,
            Control::Connect(r) => {
                self.user_disconnected = false;
                self.opts.preferred = Some(r.clone());
                if self
                    .link
                    .as_ref()
                    .is_some_and(|l| r.match_score(&l.desc) > 0)
                {
                    return;
                }
                if self.link.is_some() {
                    let _ = self.release_all();
                    self.link = None;
                }
                let mut ports = discovery::list_ports();
                if self.mock.is_some() {
                    ports.insert(
                        0,
                        SerialPortDesc {
                            path: MOCK_PATH.into(),
                            usb: None,
                            location: None,
                        },
                    );
                }
                self.set_status(|s| s.ports = ports.clone());
                self.try_connect(&ports, Some(&r));
            }
            Control::Disconnect => {
                if self.link.is_some() {
                    let _ = self.release_all();
                }
                self.link = None;
                self.job = None;
                self.user_disconnected = true;
                self.set_status(|s| {
                    s.state = LinkState::Disconnected;
                    s.port = None;
                    s.chip = None;
                    s.job = None;
                });
            }
            Control::Rescan => {
                self.user_disconnected = false;
                self.probe_backoff.clear();
                self.probe_failures.clear();
                self.set_status(|s| s.ignored_ports.clear());
                self.next_scan = Instant::now();
            }
            Control::SetOptions(o) => {
                let mode_changed = o.mouse_mode != self.opts.mouse_mode;
                let old_mode = self.opts.mouse_mode;
                let keep_baud = self.opts.baud;
                self.opts = o;
                if self.link.is_some() {
                    // The live link already knows the working rate.
                    self.opts.baud = keep_baud;
                }
                self.apply_pointer_opts();
                if mode_changed && self.link.is_some() {
                    // Hand held buttons over from one pointer device to the
                    // other so none stays pressed on the old one.
                    let old = match old_mode {
                        MouseMode::Absolute => HidReport::MouseAbs {
                            buttons: 0,
                            x: self.state.abs_pos().0,
                            y: self.state.abs_pos().1,
                            wheel: 0,
                        },
                        MouseMode::Relative => HidReport::MouseRel {
                            buttons: 0,
                            dx: 0,
                            dy: 0,
                            wheel: 0,
                        },
                    };
                    if let Err(SendErr::Fatal(e)) = self.send(old) {
                        self.drop_link(&e);
                    }
                }
            }
            Control::RunSteps {
                label,
                steps,
                layout,
                char_delay_ms,
            } => {
                if self.link.is_none() {
                    self.set_status(|s| {
                        s.notice = Some("Not connected to a HID controller.".into())
                    });
                    return;
                }
                self.start_job(label, steps, layout, char_delay_ms);
            }
            Control::CancelJob => {
                if self.job.take().is_some() {
                    let r = self.state.set_modifiers(0);
                    let mut res = self.send_opt(r);
                    for k in self.state.keys() {
                        if res.is_ok() && k != 0 {
                            let r = self.state.key_up(k);
                            res = self.send_opt(r);
                        }
                    }
                    if let Err(SendErr::Fatal(e)) = res {
                        self.drop_link(&e);
                    }
                    self.set_status(|s| s.job = None);
                }
            }
            Control::ReadChipConfig => {
                let addr = self.opts.address;
                if let Some(link) = self.link.as_mut() {
                    match discovery::get_config(link.t.as_mut(), addr) {
                        Ok(cfg) => self.set_status(|s| s.chip_config = cfg),
                        Err(e) => self.drop_link(&e.to_string()),
                    }
                }
            }
            Control::ConfigureBaud(baud) => self.configure(Some(baud)),
            Control::FactoryReset => self.configure(None),
        }
    }

    /// Write a KVM configuration (or factory defaults when `baud` is None).
    fn configure(&mut self, baud: Option<u32>) {
        let addr = self.opts.address;
        let Some(link) = self.link.as_mut() else {
            self.set_status(|s| s.notice = Some("Connect to the controller first.".into()));
            return;
        };
        let t = link.t.as_mut();
        let result: Result<String, String> = (|| {
            let frame = match baud {
                Some(b) => {
                    let cfg = discovery::get_config(t, addr)
                        .map_err(|e| e.to_string())?
                        .ok_or("the controller did not return its configuration")?;
                    ch9329::set_para_cfg(addr, &cfg.for_kvm(b))
                }
                None => ch9329::set_default_cfg(addr),
            };
            t.write_all(frame.as_bytes()).map_err(|e| e.to_string())?;
            let mut p = Parser::new();
            let r = discovery::read_reply(t, &mut p, frame.cmd(), Duration::from_millis(600))
                .map_err(|e| e.to_string())?
                .ok_or("no reply from the controller")?;
            if r.status() != Status::Success {
                return Err(format!(
                    "the controller rejected the change: {}",
                    r.status()
                ));
            }
            Ok(match baud {
                Some(b) => format!(
                    "Saved {b} baud to the CH9329. It takes effect after the controller is power-cycled: unplug the KVM cable from both computers (or power-cycle the target) and reconnect."
                ),
                None => "Factory defaults restored (9600 baud). Power-cycle the controller to apply.".into(),
            })
        })();
        match result {
            Ok(msg) => {
                if let Some(b) = baud {
                    // Prefer the new rate on the next connection.
                    self.opts.baud = b;
                }
                let cfg = self
                    .link
                    .as_mut()
                    .and_then(|l| discovery::get_config(l.t.as_mut(), addr).ok().flatten());
                self.set_status(|s| {
                    s.notice = Some(msg);
                    s.chip_config = cfg;
                });
            }
            Err(e) => self.set_status(|s| {
                s.notice = Some(format!("Could not change the configuration: {e}"))
            }),
        }
    }
}

fn push_chord(ops: &mut VecDeque<Op>, mods: u8, keys_: &[Usage]) {
    let mod_usages: Vec<Usage> = (0..8)
        .filter(|b| mods & (1 << b) != 0)
        .map(|b| 0xE0 + b)
        .collect();
    for &m in &mod_usages {
        ops.push_back(Op::Down(m));
    }
    for &k in keys_ {
        ops.push_back(Op::Down(k));
    }
    for &k in keys_.iter().rev() {
        ops.push_back(Op::Up(k));
    }
    for &m in mod_usages.iter().rev() {
        ops.push_back(Op::Up(m));
    }
}

fn permission_hint(path: &str) -> String {
    if cfg!(target_os = "linux") {
        format!(
            "Permission denied opening {path}. Add your user to the serial group (usually 'dialout' or 'uucp'): sudo usermod -aG dialout $USER, then log out and back in."
        )
    } else {
        format!("Permission denied opening {path}. Another application may be using the port.")
    }
}
