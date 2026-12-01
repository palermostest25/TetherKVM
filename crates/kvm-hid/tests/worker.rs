//! End-to-end tests of the HID worker against the CH9329 simulator:
//! connection, reconnection, hot-unplug, power loss, coalescing, typing and
//! stuck-key prevention.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kvm_core::hid::{MouseButton, MouseMode};
use kvm_core::keys::usage as u;
use kvm_core::layout::Layout;
use kvm_core::macros;
use kvm_hid::discovery::MOCK_PATH;
use kvm_hid::mock::{MockConfig, MockHandle};
use kvm_hid::{Control, HidController, HidOptions, InputEvent, LinkState};

fn start(cfg: MockConfig, opts: HidOptions) -> (HidController, MockHandle) {
    let mock = MockHandle::new(cfg);
    let c = HidController::spawn(opts, Some(mock.clone()), Arc::new(|| {}));
    (c, mock)
}

fn wait_until(what: &str, timeout: Duration, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed() < timeout {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}

fn connected(c: &HidController) -> bool {
    c.status().state == LinkState::Connected
}

/// Wait until the worker has processed everything sent so far.
fn settle(c: &HidController, mock: &MockHandle) {
    let mut last = mock.frames_received();
    let mut stable = 0;
    let t = Instant::now();
    while stable < 10 && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
        let now = mock.frames_received();
        if now == last && c.status().job.is_none() {
            stable += 1;
        } else {
            stable = 0;
        }
        last = now;
    }
}

#[test]
fn connects_with_auto_baud_and_records_port() {
    let (c, _m) = start(
        MockConfig {
            chip_baud: 115_200,
            ..Default::default()
        },
        HidOptions::default(),
    );
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    let s = c.status();
    assert_eq!(s.baud, 115_200);
    assert_eq!(s.port.unwrap().path, MOCK_PATH);
    assert!(s.chip.unwrap().target_connected);
    assert!(s.chip_config.is_some());
}

#[test]
fn keys_reach_target_and_release_all_clears() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::Key {
        usage: u::LEFT_CTRL,
        down: true,
    });
    c.input(InputEvent::Key {
        usage: u::LEFT_ALT,
        down: true,
    });
    c.input(InputEvent::Key {
        usage: u::DELETE,
        down: true,
    });
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.modifiers, 0x05);
    assert_eq!(t.keys[0], u::DELETE);
    // Focus loss / capture release path.
    c.input(InputEvent::ReleaseAll);
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.modifiers, 0);
    assert_eq!(t.keys, [0; 6]);
}

#[test]
fn absolute_motion_and_buttons() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::MoveAbs { x: 1024, y: 3072 });
    c.input(InputEvent::Button {
        button: MouseButton::Left,
        down: true,
    });
    c.input(InputEvent::MoveAbs { x: 2048, y: 2048 });
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.buttons, 0x01, "drag in progress");
    assert!((t.cursor.0 - 960.0).abs() < 1.0 && (t.cursor.1 - 540.0).abs() < 1.0);
    c.input(InputEvent::Button {
        button: MouseButton::Left,
        down: false,
    });
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.buttons, 0);
    assert_eq!(t.clicks, 1);
}

#[test]
fn relative_motion_is_coalesced_but_complete() {
    let opts = HidOptions {
        mouse_mode: MouseMode::Relative,
        ..Default::default()
    };
    let (c, m) = start(MockConfig::default(), opts);
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    settle(&c, &m);
    m.reset_target(); // cursor at the centre (960, 540)
    let before = m.frames_received();
    for _ in 0..500 {
        c.input(InputEvent::MoveRel { dx: 0.5, dy: -0.25 });
    }
    settle(&c, &m);
    let t = m.target();
    assert!(
        (t.cursor.0 - (960.0 + 250.0)).abs() < 1.5,
        "x {}",
        t.cursor.0
    );
    assert!(
        (t.cursor.1 - (540.0 - 125.0)).abs() < 1.5,
        "y {}",
        t.cursor.1
    );
    let packets = m.frames_received() - before;
    assert!(
        packets < 200,
        "500 events should coalesce, sent {packets} packets"
    );
}

#[test]
fn typing_text_and_macros() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.control(Control::RunSteps {
        label: "paste".into(),
        steps: vec![macros::Step::Text("Hello, World! 123 ~_+".into())],
        layout: Layout::Us,
        char_delay_ms: 0,
    });
    wait_until("typing", Duration::from_secs(10), || {
        m.target().typed == "Hello, World! 123 ~_+"
    });
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.modifiers, 0, "no modifier left held after typing");
    assert_eq!(t.keys, [0; 6]);
    // Repeated characters must each register.
    c.control(Control::RunSteps {
        label: "repeat".into(),
        steps: macros::parse("type: aa\nrepeat 2 Backspace").unwrap(),
        layout: Layout::Us,
        char_delay_ms: 0,
    });
    wait_until("macro", Duration::from_secs(10), || {
        m.target().typed == "Hello, World! 123 ~_+"
    });
    settle(&c, &m);
    assert_eq!(m.target().typed, "Hello, World! 123 ~_+");
}

#[test]
fn cancel_job_releases_keys() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.control(Control::RunSteps {
        label: "slow".into(),
        steps: macros::parse("hold Shift\nwait 5000\nA").unwrap(),
        layout: Layout::Us,
        char_delay_ms: 0,
    });
    wait_until("shift held", Duration::from_secs(5), || {
        m.target().modifiers == 0x02
    });
    c.control(Control::CancelJob);
    wait_until("released", Duration::from_secs(5), || {
        m.target().modifiers == 0
    });
    assert!(c.status().job.is_none());
}

#[test]
fn unplug_and_replug_reconnects_and_cleans_state() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    let serial0 = c.status().connection_serial;
    c.input(InputEvent::Key {
        usage: u::A,
        down: true,
    });
    settle(&c, &m);
    assert_eq!(m.target().keys[0], u::A);
    m.update(|cfg| cfg.unplugged = true);
    // Any I/O now fails; the worker must notice and go back to searching.
    c.input(InputEvent::Key {
        usage: u::B,
        down: true,
    });
    wait_until("link loss", Duration::from_secs(5), || !connected(&c));
    assert!(c.status().last_error.unwrap().contains("lost"));
    // Inputs while disconnected are dropped, not replayed later.
    c.input(InputEvent::Key {
        usage: u::C,
        down: true,
    });
    m.power_cycle();
    m.update(|cfg| cfg.unplugged = false);
    wait_until("reconnect", Duration::from_secs(8), || {
        connected(&c) && c.status().connection_serial > serial0
    });
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.keys, [0; 6], "no stale keys after reconnect");
    assert!(c.status().stats.dropped_inputs >= 1);
}

#[test]
fn chip_power_loss_and_recovery() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    m.update(|cfg| cfg.powered = false);
    for _ in 0..4 {
        c.input(InputEvent::Key {
            usage: u::A,
            down: true,
        });
        c.input(InputEvent::Key {
            usage: u::A,
            down: false,
        });
    }
    wait_until("not responding", Duration::from_secs(5), || {
        c.status().state == LinkState::NotResponding
    });
    m.update(|cfg| cfg.powered = true);
    wait_until("responding", Duration::from_secs(5), || connected(&c));
}

#[test]
fn target_usb_state_is_reported() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    m.update(|cfg| cfg.target_usb_connected = false);
    wait_until("usb state", Duration::from_secs(5), || {
        c.status().chip.is_some_and(|i| !i.target_connected)
    });
    assert!(c.status().summary().contains("target USB not connected"));
}

#[test]
fn corrupted_replies_do_not_break_the_link() {
    let (c, m) = start(
        MockConfig {
            corrupt_every: 3,
            ..Default::default()
        },
        HidOptions::default(),
    );
    wait_until("connect", Duration::from_secs(8), || connected(&c));
    for i in 0..30u16 {
        c.input(InputEvent::MoveAbs {
            x: i * 10,
            y: i * 10,
        });
        c.input(InputEvent::Button {
            button: MouseButton::Left,
            down: i % 2 == 0,
        });
    }
    settle(&c, &m);
    assert!(c.status().stats.bad_checksums > 0 || c.status().stats.timeouts > 0);
    c.input(InputEvent::ReleaseAll);
    settle(&c, &m);
    assert_eq!(m.target().buttons, 0);
}

#[test]
fn error_status_is_counted() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    m.update(|cfg| cfg.force_error = Some(kvm_core::ch9329::Status::ErrOperate));
    c.input(InputEvent::Key {
        usage: u::A,
        down: true,
    });
    settle(&c, &m);
    assert!(c.status().stats.errors >= 1);
    assert!(c.status().last_error.unwrap().contains("0xE6"));
}

#[test]
fn mode_switch_hands_over_buttons() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::Button {
        button: MouseButton::Right,
        down: true,
    });
    settle(&c, &m);
    assert_eq!(m.target().buttons, 0x02);
    c.control(Control::SetOptions(HidOptions {
        mouse_mode: MouseMode::Relative,
        ..Default::default()
    }));
    c.input(InputEvent::Button {
        button: MouseButton::Right,
        down: false,
    });
    settle(&c, &m);
    assert_eq!(m.target().buttons, 0);
}

#[test]
fn side_buttons_become_browser_navigation() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::Button {
        button: MouseButton::Back,
        down: true,
    });
    c.input(InputEvent::Button {
        button: MouseButton::Back,
        down: false,
    });
    settle(&c, &m);
    let log = m.target().kb_log;
    assert!(log
        .iter()
        .any(|(mods, keys)| *mods == 0x04 && keys[0] == u::ARROW_LEFT));
    assert_eq!(m.target().modifiers, 0);
}

#[test]
fn shutdown_releases_everything() {
    let (mut c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::Key {
        usage: u::LEFT_GUI,
        down: true,
    });
    c.input(InputEvent::Button {
        button: MouseButton::Left,
        down: true,
    });
    settle(&c, &m);
    assert_eq!(m.target().modifiers, 0x08);
    c.shutdown(Duration::from_secs(2));
    let t = m.target();
    assert_eq!(t.modifiers, 0);
    assert_eq!(t.buttons, 0);
}

#[test]
fn configure_baud_takes_effect_after_power_cycle() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.control(Control::ConfigureBaud(115_200));
    wait_until("notice", Duration::from_secs(5), || {
        c.status().notice.is_some()
    });
    assert!(c.take_notice().unwrap().contains("115200"));
    assert_eq!(c.status().chip_config.unwrap().baud(), 115_200);
    // Simulate unplug/replug; the worker should rediscover at the new rate.
    m.update(|cfg| cfg.unplugged = true);
    c.input(InputEvent::Key {
        usage: u::A,
        down: true,
    });
    wait_until("loss", Duration::from_secs(5), || !connected(&c));
    m.power_cycle();
    m.update(|cfg| cfg.unplugged = false);
    wait_until("reconnect", Duration::from_secs(8), || connected(&c));
    assert_eq!(c.status().baud, 115_200);
}

#[test]
fn horizontal_scroll_uses_shift_wheel() {
    let (c, m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.input(InputEvent::Scroll(kvm_core::pointer::ScrollInput::Lines {
        x: 2.0,
        y: 0.0,
    }));
    c.input(InputEvent::Scroll(kvm_core::pointer::ScrollInput::Lines {
        x: 0.0,
        y: 3.0,
    }));
    settle(&c, &m);
    let t = m.target();
    assert_eq!(t.scroll_total, 3 - 2);
    assert!(t.kb_log.iter().any(|(mods, _)| *mods == 0x02));
    assert_eq!(t.modifiers, 0);
}

#[test]
fn manual_disconnect_stops_auto_connect() {
    let (c, _m) = start(MockConfig::default(), HidOptions::default());
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    c.control(Control::Disconnect);
    wait_until("disconnected", Duration::from_secs(5), || {
        c.status().state == LinkState::Disconnected
    });
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(c.status().state, LinkState::Disconnected);
    c.control(Control::Rescan);
    wait_until("reconnect", Duration::from_secs(5), || connected(&c));
}

#[test]
fn unknown_silent_ports_stop_being_probed_until_rescan() {
    // A powered-off / non-KVM device that never answers must not be opened
    // (and DTR-toggled) forever; a manual rescan probes it again.
    let (c, m) = start(
        MockConfig {
            powered: false,
            ..Default::default()
        },
        HidOptions::default(),
    );
    wait_until("give up", Duration::from_secs(60), || {
        c.status().ignored_ports.iter().any(|p| p == MOCK_PATH)
    });
    assert_eq!(m.frames_received(), 0, "unpowered chip never parses frames");
    m.update(|cfg| cfg.powered = true);
    std::thread::sleep(Duration::from_secs(7));
    assert_ne!(
        c.status().state,
        LinkState::Connected,
        "gave up after repeated failures"
    );
    c.control(Control::Rescan);
    wait_until("connect after rescan", Duration::from_secs(10), || {
        connected(&c)
    });
}

#[test]
fn releasing_in_relative_mode_does_not_move_the_cursor() {
    // Regression: release-all used to send an absolute report to clear the
    // other pointer interface, which teleported the target cursor.
    let opts = HidOptions {
        mouse_mode: MouseMode::Relative,
        ..Default::default()
    };
    let (c, m) = start(MockConfig::default(), opts);
    wait_until("connect", Duration::from_secs(5), || connected(&c));
    settle(&c, &m);
    m.reset_target();
    c.input(InputEvent::MoveRel {
        dx: 100.0,
        dy: 50.0,
    });
    settle(&c, &m);
    let before = m.target().cursor;
    assert!((before.0 - 1060.0).abs() < 1.0 && (before.1 - 590.0).abs() < 1.0);
    c.input(InputEvent::ReleaseAll);
    settle(&c, &m);
    assert_eq!(m.target().cursor, before);
    // A button held in absolute mode is still released after switching.
    c.control(Control::SetOptions(HidOptions::default()));
    c.input(InputEvent::Button {
        button: MouseButton::Left,
        down: true,
    });
    settle(&c, &m);
    c.control(Control::SetOptions(opts_rel()));
    c.input(InputEvent::ReleaseAll);
    settle(&c, &m);
    assert_eq!(m.target().buttons, 0);
}

fn opts_rel() -> HidOptions {
    HidOptions {
        mouse_mode: MouseMode::Relative,
        ..Default::default()
    }
}
