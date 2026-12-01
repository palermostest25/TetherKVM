# Platform notes and known limitations

## Windows (10/11, x64 and ARM64)

* **Pointer capture**: relative mode confines the cursor to the window and
  reads raw mouse input (WM_INPUT), so motion is unbounded. Windows has no
  true pointer *lock*; the hidden cursor is periodically re-centred, which
  does not affect the deltas.
* **System shortcuts**: while controlling, a low-level keyboard hook sends
  Win, Alt+Tab, Alt+Esc, Ctrl+Esc, Win+L… to the target instead of Windows.
  **Ctrl+Alt+Delete cannot be intercepted by any application** (secure
  attention sequence); use *Keys › System › Ctrl+Alt+Delete* or the pinned
  macro button.
* **Drivers**: CH340/CH341 cables need WCH's driver; Windows Update installs
  it automatically on most systems. UVC capture cards need no driver.
* **Camera privacy**: if *Settings › Privacy & security › Camera › Let
  desktop apps access your camera* is off, video fails with an explanation.
* Builds are **not Authenticode-signed**; SmartScreen may warn on first run.

## macOS (11+, Apple Silicon and Intel)

* **Permissions**: the first start asks for *Camera* access (capture cards are
  cameras to macOS) and, if audio is enabled, *Microphone*. The app explains
  this in the video area until permission is granted. Serial ports need no
  permission.
* **Pointer capture** uses true pointer lock (`CGAssociateMouseAndMouseCursorPosition`)
  in both modes. In absolute mode the app draws its own small cursor while
  locked, because macOS cannot confine without locking.
* macOS mouse deltas are already accelerated; the target applies its own
  acceleration on top in relative mode. Lower the relative sensitivity if
  the target pointer feels fast.
* **System shortcuts**: ⌘Tab, ⌘Space, Mission Control and screenshot
  shortcuts are handled by macOS before any app and are not forwarded
  (capturing them needs an Accessibility-permission event tap, deliberately
  not requested). Use the *Keys* menu. All other ⌘ combinations (⌘Q, ⌘W,
  ⌘H…) go to the target while controlling, because the app installs no
  menu shortcuts. When not controlling, ⌘Q quits.
* Caps Lock is reported by macOS as a toggle; the app converts each change
  into a full press+release so the target's Caps Lock state follows.
* CH340 cables work with the built-in driver on macOS 11+ (`/dev/cu.usbserial-*`);
  older WCH drivers create `/dev/cu.wchusbserial*` (also supported).
* Builds are ad-hoc signed only, **not notarised**: right-click › Open on
  first launch, or `xattr -dr com.apple.quarantine "/Applications/DezKVM Desktop.app"`.
* Video is delivered as NV12 by AVFoundation (it decodes MJPEG cards
  itself); the requested frame rate is applied when the format supports it.

## Linux (x64 and ARM64; X11 and Wayland)

* **Serial permissions**: the `.deb` installs a udev rule giving the
  logged-in user access to WCH (CH340/CH341/CH343/CH9102) adapters. With
  the AppImage, either copy `usr/share/doc/dezkvm-desktop/70-dezkvm-desktop.rules`
  to `/etc/udev/rules.d/` or join the `dialout` group (`uucp` on Arch).
  Permission errors are explained in the HID menu.
* **Video permissions**: `/dev/video*` is normally accessible to the
  desktop user (systemd `uaccess`); otherwise join the `video` group.
* **X11**: relative mode confines the pointer and uses XInput2 raw motion;
  OS shortcuts are captured with `XGrabKeyboard` while controlling.
* **Wayland**: pointer lock uses `zwp_pointer_constraints_v1` and raw motion
  `zwp_relative_pointer_v1` (supported by GNOME, KDE, Sway, Hyprland).
  Compositor shortcuts (Super, Alt+Tab) stay with the compositor: the
  keyboard-shortcuts-inhibit protocol is not exposed by winit. Use the Keys
  menu. Wayland does not let applications move the cursor, so after releasing an
  absolute-mode capture the local pointer stays where it was.
* GPU: Vulkan (Mesa, NVIDIA) is preferred; OpenGL ES is the fallback for old
  hardware. In VMs without GPU acceleration, software rendering (llvmpipe)
  works but costs CPU.

## Hardware limits (all platforms)

* The CH9329 mouse report has **three buttons and one vertical wheel**.
  Back/Forward buttons are sent as Alt+← / Alt+→ and horizontal scrolling as
  Shift+wheel (both configurable).
* Absolute positioning works on desktop operating systems; most BIOS/UEFI
  setup screens only accept relative mice — switch to *Relative* there.
* At the factory default 9600 baud each HID packet takes ≈ 22 ms; motion is
  coalesced so it stays responsive, but 115200 (Settings › Controller) is
  much smoother.
* USB 2 capture cards (MS2109) deliver 1080p only as MJPEG at 30 fps; raw
  YUY2 1080p needs a USB 3 card (MS2130 etc.).
* OCR is not included (it would require bundling large models); the brief
  lists it as optional.
