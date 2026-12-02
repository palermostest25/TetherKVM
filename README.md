<p align="center">
  <img src="app/assets/icon-256.png" width="128" height="128" alt="TetherKVM icon">
</p>

<h1 align="center">TetherKVM</h1>

<p align="center">
  <b>Turn your laptop into the screen, keyboard and mouse of any computer.</b><br>
  A native, offline app for USB HDMI capture cards and CH9329 KVM cables.
</p>

<p align="center">
  <a href="https://github.com/palermostest25/TetherKVM/actions/workflows/ci.yml"><img src="https://github.com/palermostest25/TetherKVM/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/palermostest25/TetherKVM/releases"><img src="https://img.shields.io/github/v/release/palermostest25/TetherKVM?include_prereleases&label=download" alt="Download"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--3.0--or--later-blue" alt="Licence: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="Platforms">
</p>

---

A rack server with no monitor, a mini PC that won't boot, a machine whose
network is down: plug a cheap HDMI capture card and a CH9329 keyboard/mouse
cable into it, connect both to your laptop, and TetherKVM gives you its screen
in a window and your keyboard and mouse on it — including the BIOS, boot
menus and OS installers.

Nothing is installed on the computer you control, and nothing needs a
network. It is a "crash cart" that fits in a laptop bag.

<p align="center">
  <img src="docs/images/screenshot.png" width="820" alt="TetherKVM window: device menus and controls in the toolbar, the target's screen in the middle, and frame rate, HID and lock-key status at the bottom">
  <br><sub>Demo mode (<code>--demo</code>), with a simulated capture card and controller.</sub>
</p>

## Why TetherKVM

* **Native and small.** Written in Rust (winit + wgpu + egui). No Electron, no
  browser, no web server, no localhost ports. Starts in well under a second;
  the Linux `.deb` is about 5 MB.
* **Offline and private.** No accounts, analytics, telemetry or update
  checks. It never opens a network connection.
* **Plug and play.** Finds the capture card and the cable on its own, in
  any order, remembers them, and reconnects after they are unplugged.
* **A mouse that behaves.** Click the picture to take control. Absolute mode
  puts the target's cursor exactly under yours; relative mode uses native
  pointer lock with raw input for BIOS setup, installers and games. The pointer
  cannot slip out of the window, and letterboxing, HiDPI and zoom are
  accounted for.
* **A real keyboard.** All keys and modifiers, Windows/⌘ key combinations and
  Alt+Tab, Ctrl+Alt+Del, BIOS keys, media and power keys, non-US target
  layouts, Mac↔PC modifier mapping.
* **No stuck keys.** Everything is released when you let go, switch windows,
  unplug the cable or quit.
* **The tools you need on site.** Paste text as keystrokes, an on-screen
  keyboard, macros, screenshots, recording, audio passthrough, colour
  controls, zoom and pan, and several KVMs side by side.

## Download

Get the latest build from the
**[Releases page](https://github.com/palermostest25/TetherKVM/releases)**.

| System | Download | First run |
|---|---|---|
| **macOS 11+** (Apple Silicon and Intel) | `TetherKVM-…-macos-universal.dmg` | Drag to Applications. The app is not notarised yet: right-click › **Open** the first time, then allow **Camera** access (capture cards are cameras to macOS). |
| **Windows 10/11** (x64, ARM64) | `…-setup.exe` or `…-portable.zip` | Not code-signed yet: SmartScreen › **More info** › **Run anyway**. |
| **Linux** (x64, ARM64) | `.AppImage` (any distro) or `.deb` (Debian/Ubuntu 22.04+) | The `.deb` installs a udev rule so the cable works without joining `dialout`. |

Development builds of every commit are attached to the
[CI runs](https://github.com/palermostest25/TetherKVM/actions/workflows/ci.yml)
(you need to be signed in to GitHub to download them).

## What you need

```
          HDMI out ─────► HDMI capture card ─── USB ───►
 Target                                                   Your laptop
 computer  USB port ◄──── CH9329 KVM cable ──── USB ◄───  running TetherKVM
```

| Part | Works with |
|---|---|
| **HDMI capture card** (any UVC "USB Video" device) | MacroSilicon MS2109 (USB 2, 1080p30 MJPEG) and MS2130 (USB 3, 1080p60), and other UVC cards. MJPEG, YUY2 and NV12 formats. |
| **Keyboard/mouse controller** | WCH **CH9329** in protocol mode, at any baud rate (9600 factory default; 115200 recommended and can be set from the app). |
| **USB-serial bridge** | CH340 / CH341 / CH343 / CH9102, as built into integrated "USB KVM" cables, plus CP210x, FT232 and PL2303 adapters wired to a CH9329. |

Cables that put the capture chip and the CH9329 in one housing, and boards
such as [DezKVM-Go](https://github.com/tobychui/DezKVM-Go), use the same chips
and appear to TetherKVM as the two separate devices above.

## Quick start

1. Open **TetherKVM**.
2. Connect the capture card: target's HDMI → card → your laptop.
3. Connect the KVM cable: target's USB ← cable → your laptop.
4. When both dots in the toolbar are green, **click the picture** to take control.
5. To get your mouse and keyboard back, press **Right Ctrl** (**Ctrl+Option**
   on a Mac) or **hold Escape**. Switching to another window also lets go.

No hardware with you? Start it with `--demo` to try everything against a
simulated capture card and controller (on macOS:
`/Applications/TetherKVM.app/Contents/MacOS/tetherkvm --demo`).

## Using it

### Toolbar

| Control | What it does |
|---|---|
| **Video** | Choose the capture card and its resolution/frame rate, rescan, stop or start. |
| **Keyboard & mouse** | Choose the serial port and baud rate, rescan, disconnect, release all keys. Hover to see whether the target has enumerated the USB device, and its Num/Caps/Scroll Lock lights. |
| **Ctrl+Alt+Del** and **⌘ shortcuts** | Ctrl+Alt+Del, Windows and macOS shortcuts, BIOS keys (Del, F2, F12, …), Linux console switching, media and power keys, and your macros. Pinned macros get their own buttons. |
| **Paste** | Types text, or your clipboard, into the target as keystrokes, using the target's keyboard layout (US, UK, DE, FR, ES). |
| **On-screen keyboard** | Every key, with sticky modifiers. |
| **Absolute / Relative** | Absolute: the target's cursor follows yours (desktop operating systems). Relative: pointer lock, for BIOS/UEFI, installers and games. |
| **Screenshot / Record** | PNG screenshots and Motion-JPEG AVI recordings (MJPEG cards are recorded without re-encoding). |
| **View** | Fit, native 1:1 or fill; zoom and pan; aspect ratio; smooth or sharp scaling; always on top; new session window. |
| **Audio** | Play the capture card's audio on your laptop, with volume and mute. |
| **Settings** | Everything below, plus diagnostics. |

Shortcuts while you are **not** controlling the target: `F11` full screen,
`Ctrl/⌘+Shift+S` screenshot, `Ctrl/⌘+Shift+R` record, `Ctrl/⌘+Shift+V` paste
clipboard, `Ctrl/⌘+Shift+K` on-screen keyboard, `Ctrl/⌘+,` settings,
`Ctrl/⌘ + / − / 0` zoom, `Ctrl/⌘ + scroll` zoom at the pointer.

### Settings

* **Keyboard & mouse:** release shortcut and hold-Escape release, relative
  sensitivity, scroll speed and direction, trackpad scrolling, horizontal
  scrolling, side buttons as back/forward, Mac↔PC modifier mapping,
  capturing OS shortcuts (Windows key, Alt+Tab), typing speed and target layout.
* **Controller:** read the CH9329's configuration, switch it to 115200 baud
  (applies after the cable is power-cycled), restore factory defaults.
* **Video:** brightness, contrast, saturation and gamma (applied on the GPU, no
  added latency), no-signal detection.
* **Macros:** one step per line, for example `Ctrl+Alt+Delete`, `wait 500`,
  `type: hello`, `hold Shift`, `release all`, `media Mute`, `repeat 3 Tab`.
* **Profiles:** remember several capture card, cable and mode combinations.
* **Diagnostics:** frame rates, decode time, capture-to-display latency, HID
  round-trip time, errors, memory and GPU.

### Several computers at once

**View › New session window** opens another window with its own settings
(`--session <name>`). Devices in use by one window are skipped by the
others, so two capture cards and two cables can run side by side.

### Command line

```
tetherkvm [--demo] [--session NAME] [--settings FILE] [--reset-settings]
          [--list-devices] [--log LEVEL] [--version] [--help]
```

`--list-devices` prints the serial ports, capture cards and video modes
TetherKVM can see, which is the first thing to check if a device is not found.

### Where things are stored

| | Settings | Log |
|---|---|---|
| macOS | `~/Library/Application Support/TetherKVM` | same folder |
| Windows | `%APPDATA%\TetherKVM\config` | `%LOCALAPPDATA%\TetherKVM\data` |
| Linux | `~/.config/tetherkvm` | `~/.local/share/tetherkvm` |

Screenshots and recordings go to `Pictures/TetherKVM` and `Videos/TetherKVM`
unless you choose another folder. Uninstalling leaves your settings; delete the
folder to remove them.

## Platform notes

Wayland, macOS and Windows each limit what an app may capture (for example,
macOS keeps ⌘Tab for itself, and Windows reserves the real Ctrl+Alt+Del; use
the toolbar button instead). [docs/PLATFORM_NOTES.md](docs/PLATFORM_NOTES.md)
lists the details and permissions for each system.

## Project status

TetherKVM is a **preview**. The protocol, input, video and device-handling
code is tested automatically on Linux, Windows and macOS against simulated
devices, and end-to-end tests drive the real window on Linux. Testing with real
capture cards and cables is under way. [docs/STATUS.md](docs/STATUS.md) lists exactly what has been
verified, and how.

Reports from real hardware are the most useful contribution right now: if a
capture card or cable doesn't work, [open an issue](https://github.com/palermostest25/TetherKVM/issues/new/choose)
with the output of `tetherkvm --list-devices` and `tetherkvm --log debug`.
[docs/HARDWARE_VALIDATION.md](docs/HARDWARE_VALIDATION.md) is the checklist used
to validate a device.

## Building from source

You need Rust (the version is pinned in `rust-toolchain.toml` and installed by
rustup automatically) and:

* **Linux:** `sudo apt install libasound2-dev libxkbcommon-dev libwayland-dev clang libclang-dev`
* **macOS:** Xcode command-line tools
* **Windows:** Visual Studio Build Tools (MSVC)

```bash
cargo build --release
```

```bash
./target/release/tetherkvm --demo
```

Audio passthrough is a default feature; `cargo build --release
--no-default-features` builds without it.

### Tests

```bash
cargo test --workspace
```

```bash
scripts/e2e-demo.sh target/release/tetherkvm
```

* **Unit tests** cover the CH9329 protocol against every example in the WCH
  datasheet, a fuzzed frame parser, keyboard and mouse reports, rollover,
  modifier mapping, coordinate mapping (letterbox, HiDPI, zoom), the release
  shortcut, layouts, macros, settings recovery, MJPEG/YUV decoding, no-signal
  detection, AVI writing and audio resampling.
* **Integration tests** run the HID worker against a byte-accurate CH9329
  simulator: auto-baud, unplug and replug, power loss, corrupted replies,
  coalescing, typing, mode switches and clean shutdown.
* **End-to-end tests** (`scripts/e2e-demo*.sh`) drive the real window under
  Xvfb with xdotool: capture, typing, absolute and relative mouse, release
  shortcuts, focus loss, screenshots and recording.

### Packaging

`packaging/linux/build-appimage.sh`, `packaging/linux/build-deb.sh`,
`packaging/macos/build-app.sh` and `packaging/windows/package.ps1` build the
packages; [`.github/workflows/ci.yml`](.github/workflows/ci.yml) runs them for
every platform and publishes a release when a `v*` tag is pushed. Regenerate the
licence notices with `python3 scripts/gen-licenses.py` and the icons with
`python3 packaging/make_icons.py`.

### Layout

```
crates/kvm-core    protocol, HID state, layouts, coordinates, settings (no I/O)
crates/kvm-hid     serial transport, discovery, HID worker, CH9329 simulator
crates/kvm-video   capture backends (V4L2, Media Foundation, AVFoundation), decoding, recording
crates/kvm-audio   capture-card audio passthrough
app                window, GPU renderer, input capture, UI
```

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the design: threads,
latency, input capture on each OS, and why each choice was made.

## Credits and licence

TetherKVM is free software under the
[GNU General Public License v3.0 or later](LICENSE).

It grew out of a native client written for
[DezKVM-Go](https://github.com/tobychui/DezKVM-Go) by Toby Chui (GPL-3.0), whose
CH9329 handling, device detection and no-signal detection it builds on, and it
takes ideas from [LinkKVM](https://github.com/robinmind8/LinkKVM) (MIT). The
interface uses the [Inter](https://rsms.me/inter/) typeface (SIL Open Font
Licence). All third-party licences are listed in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) and shipped in full with
every package.
