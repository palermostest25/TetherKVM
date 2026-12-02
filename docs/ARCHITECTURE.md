# TetherKVM — architecture and design decisions

## 1. Upstream analysis

TetherKVM started as a native desktop client inside a fork of DezKVM-Go and
became its own project. It is written from scratch in Rust and builds on two
existing projects:

### [DezKVM-Go](https://github.com/tobychui/DezKVM-Go) (Toby Chui, GPL-3.0)

A web application (vanilla JS) that talks to the CH9329 through the browser's
Web Serial API and shows the capture card through `getUserMedia`. Strengths
that were carried over:

* **Proven CH9329 usage** — wait for the chip's reply after every frame,
  coalesce pointer motion while a transaction is in flight, 115200 baud
  configuration routine (bytes 3–6 of the parameter block, big endian).
* **Capture card detection** by VID:PID (`534d:2109`, `345f:2109`) with
  tiered fallbacks.
* **"No signal" detection** of the MS2109 colour bars (ported to
  `kvm-video/src/nosignal.rs`, including the pillarbox scan).
* Features: paste box (typing through HID), on-screen keyboard, hot-key
  menu (Windows, macOS, Linux virtual consoles, Magic SysRq), screenshots,
  recording, scroll inversion, absolute/relative modes.

Limitations addressed: it needs Chromium (Web Serial), HTTPS or a local web
server, relative mode relies on the browser Pointer Lock API, and the
browser cannot capture OS shortcuts.

### [LinkKVM](https://github.com/robinmind8/LinkKVM) (MIT)

A Tauri v2 (WebView) + React application. Ideas carried over: native
desktop packaging, a settings panel, quick actions, TOML configuration, and
its macOS CH34x observations (prefer `/dev/cu.*`; some CH34x drivers
reject opening at non-9600 rates, handled by opening at 9600 then changing
the rate).

Problems found and avoided:

* **The cursor escapes the video** (the issue called out in the brief):
  both modes send `movementX/Y` deltas from DOM `mousemove` events with no
  pointer lock, so when the local pointer reaches the window edge the
  events stop. "Absolute" mode also sends *relative* packets.
* Video goes through an **ffmpeg subprocess and a local HTTP MJPEG server on
  127.0.0.1:9527** — a network listener, an external dependency, and extra
  latency/copies.
* Ships an **analytics plugin** (`tauri-plugin-aptabase`).
* Several CH9329 details disagree with the datasheet: `GET_INFO` is `0x01`
  (not `0x06`), `SET_DEFAULT_CFG` is `0x0C` (not `0x0E`), error statuses are
  `0xE1`–`0xE6` (not `0x01`–`0x05`), and the parameter-block offsets differ.

### CH9329 protocol

Implemented from the WCH document *CH9329芯片串口通信协议 V1.0*
(`kvm-core/src/ch9329.rs`); unit tests reproduce every byte-level example in
that document. Notable facts: frames are `57 AB ADDR CMD LEN DATA SUM`, the
reply code is `CMD|0x80` (or `CMD|0xC0` with a status byte on error), the
host must wait for the reply (≤ 500 ms), the mouse report defines **three
buttons only** (bits 3–7 must be zero), the absolute range is 4096×4096,
and parameter changes apply at the next power-up.

## 2. Framework evaluation

| Option | Verdict |
|---|---|
| **Tauri** (system WebView) | Rejected. Input goes through the WebView's DOM events: pointer lock and keyboard capture depend on WebKitGTK/WKWebView/WebView2 behaviour (WebKitGTK's pointer lock is unreliable, no OS-shortcut capture), video must be pushed into the WebView (LinkKVM resorted to a localhost HTTP server), and WebKitGTK is a large runtime dependency on Linux. |
| **Slint** | Good native rendering, but custom GPU video rendering and access to raw device events are less direct; the declarative layer adds little for a video-dominated UI. Licence options are also more complex. |
| **iced** | Viable, but its event model abstracts away raw device motion and physical key codes that a KVM needs. |
| **egui + winit + wgpu (chosen)** | Immediate-mode UI that is trivial to overlay on a custom video pass; we own the winit event loop, so every raw event (physical key codes incl. left/right modifiers and Intl keys, raw mouse deltas, cursor grab modes) is available *before* the UI sees it. wgpu gives Metal / DX12 / Vulkan / GL from one renderer. Small binaries, fast start-up, no runtime dependencies. |

eframe (egui's own shell) was not used, because it hides raw events and the
render pass. The app integrates `egui-winit` and `egui-wgpu` directly.

## 3. Components

```
.
├── crates/kvm-core    pure logic, no I/O (except settings file)
│     ch9329      protocol encoder, streaming parser, chip info/config
│     hid         target-side HID state (6KRO + overflow, buttons, media)
│     keys        HID usages, names, chord parser
│     layout      text → keystrokes for US/UK/DE/FR/ES target layouts
│     coords      window → video placement (fit/native/fill, zoom, pan,
│                 letterbox, HiDPI) → 0..4095 absolute coordinates
│     pointer     relative-motion and scroll accumulators
│     release     release-chord / hold-Escape state machine
│     modmap      Mac↔PC modifier mapping
│     macros      macro language
│     identity    USB-identity based device memory and ranking
│     settings    TOML settings with defaults, sanitising, atomic save
├── crates/kvm-hid     serial transport, discovery, worker thread, simulator
├── crates/kvm-video   capture backends, pipeline, decoding, AVI/PNG, simulator
├── crates/kvm-audio   optional capture-card audio passthrough (cpal)
└── app                window, GPU renderer, input routing, UI, platform hooks
```

Alternative hardware is added by implementing `kvm_hid::transport::Transport`
(for another serial HID bridge with a different frame format, a new encoder
next to `HidReport::to_ch9329`) or `kvm_video::backend::CaptureStream`.

### Threads

| Thread | Work | Hand-off |
|---|---|---|
| main | winit events, input routing, egui, GPU upload + draw | — |
| `hid-worker` | owns the serial port: discovery, probing, coalescing, ack-waiting, health checks, macros/typing | unbounded channel *in*; status mutex *out* |
| `video-capture` | device discovery, open/negotiate, dequeue frames | single-slot "latest frame" |
| `video-decode` | MJPEG → RGBA (zune-jpeg, SIMD) | single-slot "latest frame" |
| `video-record` | MJPEG pass-through / JPEG encode of raw formats | bounded(4), drops when busy |
| `audio` | cpal input → resampler → output | ring buffer capped at 120 ms |

Every video hand-off holds **one** frame; a slower consumer drops stale
frames instead of queueing them. The V4L2 driver queue is 3 buffers and is
drained immediately; macOS uses `alwaysDiscardsLateVideoFrames`.

### Input path and latency

* Pointer events are coalesced in the HID worker: consecutive motion merges
  into one packet per serial round trip, so the target always receives the
  newest position and latency is bounded by one packet (≈ 2–3 ms at 115200,
  ≈ 22 ms at 9600). Ordering between motion, buttons and keys is preserved.
* Relative motion keeps fractional remainders (no lost slow movement) and
  splits large motion into ±127 steps; backlog is capped so a stalled link
  cannot fling the cursor later.
* Raw formats (YUY2/UYVY/NV12) are uploaded as-is and converted on the GPU
  (one conversion pass at native resolution, then filtered scaling), so the
  CPU never converts colour on the display path.

### Input capture model

* **Released**: the UI owns input. Clicking the picture captures; in
  absolute mode that first click is also delivered to the target.
* **Captured**: all keys go to the target (auto-repeat is suppressed; the
  target repeats on its own). Exceptions: the release chord and a held
  Escape. The pointer is grabbed natively:
  * relative mode: `CursorGrabMode::Locked` (macOS, Wayland) or `Confined`
    (Windows, X11) with **raw device deltas** (`DeviceEvent::MouseMotion` —
    Raw Input on Windows, relative-pointer on Wayland), so motion never
    stops at a screen edge. On X11 the deltas come from a private XInput2
    connection (`platform::x11_raw`) feeding the HID worker directly: with
    XI ≥ 2.1 the X server delivers raw events both to root-window selections
    and to the grabbing client, so winit reports every motion twice while
    the pointer is grabbed (found by the end-to-end test);
  * absolute mode: `Confined`, mapping the (accelerated) cursor position
    through the letterbox; where only `Locked` exists (macOS) a virtual
    pointer integrates the deltas and a local cursor is drawn.
* OS shortcuts are captured where possible (`WH_KEYBOARD_LL` on Windows,
  `XGrabKeyboard` on X11). See `PLATFORM_NOTES.md`.
* Focus loss, capture release, controller loss and shutdown always send
  "nothing pressed" reports for keyboard, both pointer interfaces and media
  keys.

## 4. Device discovery and hot-plug

* Serial ports are enumerated every second while disconnected. Known
  USB-UART bridges (CH340/CH341/CH343/CH9102/CP210x/FT232/PL2303) are probed
  with `GET_INFO`; other ports are only used when the user selects them, so
  the app never writes to unknown serial devices.
* Baud rate: the remembered rate first, then 115200, 9600, 57600, 38400,
  19200, 14400. The working rate is remembered.
* Devices are remembered by USB VID/PID, serial number, product string and
  USB topology location, so re-plugging into another port or a changed
  `COMx`/`ttyUSBx` name still finds the same cable.
* While connected, an idle link sends `GET_INFO` every second: this detects
  a powered-off CH9329 (integrated cables are powered by the target), reports
  whether the target enumerated the HID device, and mirrors the target's
  Num/Caps/Scroll Lock LEDs in the status bar.
* Video devices are rescanned every 2 s when not streaming; a stream that
  stops delivering frames for 3 s is reopened (covers source resolution
  changes that stall some cards).
