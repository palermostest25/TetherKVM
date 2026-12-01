# DezKVM Desktop

A lightweight, fully offline desktop KVM client. Plug a USB HDMI capture card
and a CH9329 keyboard/mouse cable into your laptop, connect them to a
headless computer or server, and control it from a native window.

* **Native**: Rust with winit + wgpu + egui. No Electron, no browser, no web
  server, no localhost ports.
* **Private**: no network access, accounts, analytics or telemetry. Nothing
  is stored unless you take a screenshot, record, or save settings.
* **Plug and play**: capture card and cable are found automatically, in any
  connection order, and reconnect after unplugging.
* **Mouse that never escapes**: native pointer lock (relative mode) or
  confinement (absolute mode) with raw input, so the pointer cannot leave
  the window and stop reaching the target.
* **No stuck keys**: everything is released on focus loss, release, cable
  loss and exit.

This application lives in the `desktop/` directory of the DezKVM-Go
repository and combines ideas from [DezKVM-Go](https://github.com/tobychui/DezKVM-Go)
(GPL-3.0) and [LinkKVM](https://github.com/robinmind8/LinkKVM) (MIT). See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for what was taken from each and why.

## Supported hardware

| Part | Tested chips / examples |
|---|---|
| HDMI capture card (UVC) | MacroSilicon MS2109 (USB 2, 1080p30 MJPEG), MS2130 (USB 3, 1080p60 raw), generic "USB Video" cards, Elgato/AVerMedia UVC devices |
| HID controller | WCH CH9329 in protocol mode, any baud rate (9600 factory default, 115200 recommended) |
| Serial bridge | CH340/CH341/CH343/CH9102 (integrated KVM cables), CP210x, FT232, PL2303 |

The CH9329 keyboard/mouse protocol is implemented from the WCH datasheet and
unit-tested against every byte-level example in it.

## Install

Download the package for your system from the GitHub Actions artefacts or the
releases page.

| OS | Package | Notes |
|---|---|---|
| Windows 10/11 x64, ARM64 | `…-setup.exe` (installer, per-user by default) or `…-portable.zip` | Not code-signed: SmartScreen › *More info* › *Run anyway*. Uninstall from *Settings › Apps*. |
| macOS 11+ (Apple Silicon + Intel, universal) | `.dmg` (drag to Applications) or `.zip` | Ad-hoc signed, not notarised: right-click › *Open* the first time. Allow *Camera* access when asked. Remove by deleting the app. |
| Linux x64, ARM64 | `.AppImage` (any distro) or `.deb` (Debian/Ubuntu 22.04+) | The `.deb` adds a udev rule so CH340-type cables work without the `dialout` group. Remove with `sudo apt remove dezkvm-desktop`. |

Settings are stored in the platform config directory
(`%APPDATA%\DezKVM\DezKVM Desktop\config`, `~/Library/Application Support/org.DezKVM.DezKVM-Desktop`,
`~/.config/dezkvmdesktop`). Uninstalling keeps them; delete that folder to
remove them.

## Using it

1. Start **DezKVM Desktop**.
2. Connect the HDMI capture card (target HDMI → card → this computer).
3. Connect the KVM USB cable (target USB ← CH9329 … CH340 → this computer).
4. The two status dots in the toolbar turn green. **Click the video** to
   control the target.
5. Press **Right Ctrl** (**Ctrl+Option** on Mac), or **hold Escape**, to get
   your mouse and keyboard back. Switching to another window also releases.

### Toolbar

| Control | What it does |
|---|---|
| ● video menu | Choose the capture device and resolution/frame rate, rescan, stop/start. |
| ● HID menu | Choose the serial port, baud rate, rescan, disconnect, *Release all keys*. Hover to see the target's USB state and lock LEDs. |
| Keys | Ctrl+Alt+Del, Windows/macOS shortcuts, BIOS keys (Del, F2, F12…), Linux VT switching, media keys, power keys, your macros. Pinned macros appear as buttons next to it. |
| Clipboard | Type text (or the clipboard) into the target as keystrokes, using the target's layout (US, UK, DE, FR, ES). |
| Keyboard | On-screen keyboard with sticky modifiers. |
| Absolute / Relative | Absolute: the target cursor follows yours exactly (desktop OSes). Relative: pointer lock, for BIOS/UEFI, installers and games. |
| Camera / record | Screenshot (PNG) and recording (Motion-JPEG AVI, no re-encoding for MJPEG cards). |
| Magnifier | Fit / native 1:1 / fill, zoom and pan, aspect ratio, smooth or sharp scaling, always on top, new session window. |
| Speaker | Play the capture card's audio locally, volume, mute. |
| Gear | Settings and diagnostics. |

Local shortcuts (only while **not** controlling): `F11` fullscreen,
`Ctrl/⌘+Shift+S` screenshot, `Ctrl/⌘+Shift+R` record, `Ctrl/⌘+Shift+V` type
the clipboard, `Ctrl/⌘+Shift+K` on-screen keyboard, `Ctrl/⌘+,` settings,
`Ctrl/⌘ + / − / 0` zoom, `Ctrl/⌘ + wheel` zoom at the pointer.

### Settings highlights

* **Keyboard & mouse**: release shortcut, hold-Escape release, relative
  sensitivity, scroll speed and direction, trackpad scrolling, horizontal
  scrolling as Shift+wheel, side buttons as browser back/forward, Mac→PC
  modifier mapping, capture of OS shortcuts (Windows key, Alt+Tab), typing
  speed and target layout.
* **Controller**: read the CH9329 configuration, switch it to 115200 baud
  (takes effect after a power cycle of the cable), restore factory defaults.
* **Video**: brightness, contrast, saturation, gamma (GPU, no extra latency),
  no-signal detection.
* **Macros**: one step per line — `Ctrl+Alt+Delete`, `wait 500`,
  `type: text`, `hold Shift`, `release all`, `media Mute`, `repeat 3 Tab`.
* **Profiles**: remember several capture card + cable + mode combinations.
* **Diagnostics**: frame rates, decode time, capture-to-display latency,
  HID round-trip time, errors, memory, GPU.

### Several KVMs at once

*View › New session window* starts another window with its own settings
(`--session <name>`). Devices in use by one window are skipped by the
other, so two capture cards and two cables can be used side by side.

### Command line

```
dezkvm-desktop [--demo] [--session NAME] [--settings FILE] [--reset-settings]
               [--list-devices] [--log LEVEL] [--exit-after SECS] [--demo-report FILE]
```

`--demo` runs with a **simulated** capture card and CH9329 (clearly labelled
in the window), for trying the app or developing without hardware.
`--list-devices` prints the detected serial ports, capture devices and modes.

## Platform notes

Some behaviour differs by OS (Wayland and macOS system shortcuts,
Ctrl+Alt+Delete on Windows, permissions). See
[docs/PLATFORM_NOTES.md](docs/PLATFORM_NOTES.md).

## Building from source

Requirements: Rust 1.95+ (stable).

* Linux: `sudo apt install libasound2-dev libxkbcommon-dev libwayland-dev clang libclang-dev`
* macOS: Xcode command line tools.
* Windows: Visual Studio Build Tools (MSVC).

```bash
cd desktop
cargo build --release
```

```bash
./target/release/dezkvm-desktop --demo
```

Audio support is a default feature; build without it with
`cargo build --release --no-default-features`.

Packages: `packaging/linux/build-appimage.sh`, `packaging/linux/build-deb.sh`,
`packaging/macos/build-app.sh`, `packaging/windows/package.ps1` (all used by
`.github/workflows/desktop.yml`). Regenerate licence notices with
`python3 scripts/gen-licenses.py` and icons with `python3 packaging/make_icons.py`.

## Testing

```bash
cargo test --workspace
```

```bash
scripts/e2e-demo.sh target/release/dezkvm-desktop
```

* Unit tests: CH9329 encoding (datasheet examples), checksums, frame parser
  (chunking, garbage, bad checksums, fuzz), absolute/relative mouse reports,
  keyboard reports, 6-key rollover and overflow, modifier handling and
  remapping, coordinate mapping (letterbox, HiDPI, zoom/pan, native),
  release-shortcut state machine, layouts, macros, device identity matching,
  settings persistence/corruption handling, mode negotiation, MJPEG decoding
  (incl. frames without Huffman tables and corrupted data), YUV conversion,
  no-signal detection, AVI writing, audio resampling.
* Integration tests (`crates/kvm-hid/tests`): the HID worker against a
  protocol-accurate CH9329 **simulator** — auto-baud, unplug/replug,
  chip power loss, corrupted replies, error statuses, coalescing, typing,
  macro cancel, mode switching, shutdown release, configuration changes.
* Video pipeline tests against a **simulated** capture device (MJPEG and
  YUY2, latest-frame dropping, no-signal, recording).
* `scripts/e2e-demo.sh` drives the real application window under Xvfb with
  xdotool (capture, typing, absolute mouse, release shortcuts) against the
  simulators.

All automated tests use simulated devices. Real hardware must be validated
with [docs/HARDWARE_VALIDATION.md](docs/HARDWARE_VALIDATION.md). [docs/STATUS.md](docs/STATUS.md) lists exactly what is verified where, and [docs/MEASUREMENTS.md](docs/MEASUREMENTS.md) the measured performance.

## Licence

GPL-3.0-or-later (this repository's licence). Third-party licences are listed
in `THIRD_PARTY_LICENSES.md` and shipped in full with every package.
