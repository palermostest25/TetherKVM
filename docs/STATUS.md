# Implementation status

This page separates what has been **verified in software** (unit and
integration tests, simulated devices, automated GUI tests) from what still
needs **real-hardware validation**.

## Verified automatically (simulated devices)

| Area | How it is verified |
|---|---|
| CH9329 framing, checksums, every datasheet example, parser robustness | `kvm-core` unit tests incl. a 20 000-step fuzz loop |
| Keyboard reports, 6-key rollover + overflow, modifiers, remapping | `kvm-core` unit tests |
| Absolute/relative/wheel/media/ACPI reports | `kvm-core` unit tests |
| Coordinate mapping (letterbox, toolbar offset, HiDPI, zoom/pan, native, aspect) | `kvm-core::coords` tests |
| Release shortcut / hold-Escape state machine (incl. stale keys) | `kvm-core::release` tests |
| Text → keystrokes for US/UK/DE/FR/ES | `kvm-core::layout` tests |
| Settings persistence, unknown fields, corrupt file recovery | `kvm-core::settings` tests |
| HID worker: auto-baud, reconnect after unplug, chip power loss, corrupted replies, error statuses, coalescing, typing, cancel, mode switch, release-all without cursor jumps, shutdown release, baud reconfiguration, probe back-off | `kvm-hid/tests/worker.rs` against the CH9329 simulator |
| Video pipeline: MJPEG decode (incl. missing DHT, corrupt data), YUY2, latest-frame dropping, no-signal bars, recording, stop/restart | `kvm-video` tests against the simulated capture source |
| Full application window: click-to-capture, keyboard forwarding, absolute mapping, button hold, hold-Escape and Right Ctrl release, no input after release, focus-loss release with a held key, relative mode exactness (X11 raw input), screenshot, recording | `scripts/e2e-demo.sh`, `scripts/e2e-demo-relative.sh` (Xvfb + xdotool, Linux/X11) |
| Compiles and passes clippy for Linux, Windows (x64 and ARM64) and macOS (arm64 and x86_64) | local cross `cargo clippy` + CI |
| `.deb` install/remove (binary, desktop entry, icons, udev rule) | installed and removed in the development container |

## Implemented but only validated on real hardware by the checklist

* Real UVC capture: V4L2 (Linux), Media Foundation via nokhwa (Windows),
  native AVFoundation (macOS).
* Real serial ports and CH340/CH9329 cables on all three systems, including
  the macOS CH34x baud-rate workaround.
* Windows low-level keyboard hook, macOS pointer lock and virtual pointer,
  Wayland pointer constraints.
* Audio passthrough (cpal) with real capture-card audio.
* Packaging on Windows (Inno Setup, portable zip), macOS (universal app,
  DMG) and AppImage. These run in CI but have not been installed on those
  systems.

## Not implemented

* Offline OCR (optional in the brief): not included to avoid bundling large
  models.
* Code signing / notarisation: no credentials available; builds are
  unsigned (macOS: ad-hoc signature only).
* Capture of macOS system shortcuts (⌘Tab, ⌘Space) and Wayland compositor
  shortcuts: see `PLATFORM_NOTES.md`.
* HID controllers other than the CH9329: the transport and report
  abstractions allow adding them, but none is implemented.
