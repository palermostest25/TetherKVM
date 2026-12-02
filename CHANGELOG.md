# Changelog

## Unreleased (0.1.0)

First release as TetherKVM. The app was previously developed as
"DezKVM Desktop" in a fork of DezKVM-Go; settings saved by those builds are
imported automatically the first time TetherKVM starts.

* Native, offline client for UVC HDMI capture cards and CH9329 keyboard/mouse
  controllers on macOS (universal), Windows (x64, ARM64) and Linux (x64, ARM64).
* Automatic detection, remembering and reconnection of capture cards and cables;
  auto-baud for the CH9329.
* Absolute mouse mode and relative mode with native pointer lock and raw input;
  release with Right Ctrl (Ctrl+Option on macOS), by holding Escape, or by
  switching windows.
* Keyboard forwarding with OS-shortcut capture on Windows and X11, target
  layouts, Mac↔PC modifier mapping, paste-as-keystrokes, on-screen keyboard,
  shortcut menu and macros.
* Fit/native/fill, zoom and pan, colour controls, screenshots, MJPEG AVI
  recording, audio passthrough, profiles and several sessions side by side.
* macOS: a capture format the device rejects is reported (and a fallback format
  tried) instead of crashing the app, and CH34x cables are driven through POSIX
  termios, which the CH34x driver needs for baud rates other than 9600.
