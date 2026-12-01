# Measurements

All numbers below were measured on the development container, **not on
real KVM hardware and not on a real GPU**. Re-measure on target machines with
`scripts/measure.py` and the *Diagnostics* tab, and record the results with
the hardware checklist.

## Environment

* Linux x86_64 container, 4 vCPU Intel Xeon @ 2.1 GHz, Ubuntu 24.04.
* Xvfb virtual X server; **software rendering** (Mesa lavapipe Vulkan /
  llvmpipe). A real GPU would move the `llvmpipe-*` CPU load below onto the
  GPU and avoid the LLVM driver mappings in memory.
* Release build (`lto = "fat"`, `codegen-units = 1`, stripped).
* Demo mode uses the **simulated** capture card. It renders a synthetic
  desktop and JPEG-encodes it at 1080p60 inside the `video-capture` thread.
  That encoding is simulator overhead that does not exist with a real card,
  so it is listed separately.

## Results

| Metric | Target | Measured | Notes |
|---|---|---|---|
| Binary size (Linux x86_64) | small | 15.2 MB | Includes Vulkan + GLES backends, shader compiler, fonts. `.deb` 5.4 MB. Windows/macOS builds include only DX12/Metal. |
| Cold start → first window frame | < 2 s | 78–296 ms | Varies with the Vulkan driver initialisation. |
| Start → first video frame (demo) | — | 72–250 ms | Device discovery runs in parallel with GPU setup. |
| Idle CPU (no devices, window open) | minimal | 2.9 % of one core | 2.0 % of that is the software renderer and its swap-chain thread. The app's own threads use < 0.5 %. |
| Idle RSS (no devices) | < 100 MB | 136–143 MiB | ≈ 85 MiB of that is shared libraries mapped by the **software** Vulkan driver (LLVM alone is 55 MiB). The app's private (anonymous) memory is ≈ 31 MiB. |
| 1080p60 MJPEG streaming RSS (demo) | < 150 MB | 214–226 MiB | Includes ≈ 60 MiB of "GPU" memory, which lavapipe keeps in system RAM, plus LLVM. Private app memory ≈ 79 MiB before the frame-pool reduction (pool cut from 6 to 3 buffers). |
| MJPEG decode 1920×1080 | — | 4–5 ms per frame | zune-jpeg on one core (`video-decode` thread ≈ 26 % of a core at 60 fps). |
| Capture → display rate (demo, 1080p60) | 60 fps | 60 fps captured, 60 fps displayed | Status bar / Diagnostics. |
| Main thread at 1080p60 (upload + UI) | — | ≈ 10 % of one core | Mostly copying 8 MB RGBA frames into software-rendered textures. |
| HID packet round trip (simulator) | — | < 0.1 ms | The simulator replies instantly. Expected on hardware: ≈ 2–3 ms at 115200 baud, ≈ 22 ms at 9600 (wire time). |

### Interpretation and deviations

* **Memory targets are not met in this environment**, mainly because of
  the software Vulkan driver. The app's own allocations (≈ 31 MiB idle) fit
  well within the target. Measure again on a machine with a GPU.
* **Video and HID latency on real hardware is unmeasured.** The design bounds
  application-added latency: one frame in each hand-off slot (stale frames
  are dropped), three driver buffers, and one HID packet in flight. Use the
  glass-to-glass method in `HARDWARE_VALIDATION.md` to measure it.
* CPU figures for 1080p60 do not apply to USB 2 MS2109 cards, which deliver
  1080p at 30 fps (about half the decode load).

## How to reproduce

```bash
cd desktop && cargo build --release
```

```bash
DISPLAY=:0 python3 scripts/measure.py target/release/dezkvm-desktop --seconds 10
```

```bash
DISPLAY=:0 python3 scripts/measure.py target/release/dezkvm-desktop --demo --seconds 10
```
