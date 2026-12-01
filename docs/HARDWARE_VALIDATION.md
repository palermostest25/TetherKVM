# Hardware validation checklist

Everything below needs **real hardware**. The automated test suite runs
against simulated devices only (see `README.md › Testing`). Record the OS,
capture card (VID:PID from *Settings › Diagnostics*), cable type and baud rate
for each run.

## Capture card

- [ ] Card is detected automatically on first start (no selection needed).
- [ ] Video appears within ~2 s; *Diagnostics* shows the expected mode
      (MS2109: 1920×1080 MJPEG 30 fps; USB 3 cards: 1080p60).
- [ ] Unplug the card while streaming → "Capture device disconnected", no
      crash; replug → video resumes automatically.
- [ ] Unplug HDMI from the target → "No HDMI signal" overlay (colour bars
      detected); reconnect → picture returns.
- [ ] Change the target's resolution (e.g. 1080p → 1280×1024) → picture
      recovers without restarting the app; absolute mouse still lands
      exactly under the local pointer.
- [ ] Each mode in the resolution menu works; *Automatic* picks ≥ 30 fps.
- [ ] Fit / Native / Fill, zoom (Ctrl/⌘ + wheel) and pan behave; letterbox
      areas ignore clicks.
- [ ] Screenshot saves a correct PNG; recording produces an AVI that plays
      in VLC/mpv with correct speed; recording a raw-format (YUY2) mode
      also works.
- [ ] Audio passthrough (if the card has audio) plays with no growing delay
      over 10 minutes.
- [ ] Two capture cards + two cables: *View › New session window* controls
      the second set; neither window steals the other's devices.

## CH9329 cable

- [ ] Integrated CH340+CH9329 cable detected automatically at 9600 baud
      (factory default) and at 115200 (after configuration).
- [ ] *Settings › Controller › Write 115200* → unplug/replug → connects at
      115200 automatically.
- [ ] Unplug the cable while typing/dragging → no crash, status "Searching";
      replug → reconnects, no stuck keys or buttons on the target.
- [ ] Power the target off with the integrated cable attached → "Controller
      not responding"; power on → reconnects automatically.
- [ ] Status bar Num/Caps/Scroll LEDs follow the target's state.
- [ ] Separate CH340 adapter + CH9329 module wired by hand works the same.
- [ ] Device remembered after moving the cable to another USB port.

## Mouse

- [ ] Absolute: target cursor sits exactly under the local pointer in all
      four corners and the centre, in Fit, Native and zoomed views, on a
      HiDPI (Retina / 150 %) display.
- [ ] Absolute: moving the pointer onto the toolbar or out of the window while
      controlling does not lose control (pointer confined / virtual pointer).
- [ ] Relative: pointer is locked; moving continuously in one direction never
      stops at a screen edge; BIOS/UEFI setup can be navigated.
- [ ] Sensitivity slider changes relative speed.
- [ ] Left/right/middle click, double-click, drag-select text, drag windows.
- [ ] Back/Forward buttons navigate a browser on the target.
- [ ] Wheel scrolling (mouse and trackpad), inverted option, horizontal
      scrolling (Shift+wheel).
- [ ] Switching Absolute ↔ Relative while a button is held leaves nothing
      pressed.

## Keyboard

- [ ] All letters, digits, symbols with the same layout on both sides;
      a German/French host and target layout pair.
- [ ] Left/right modifiers, AltGr characters (e.g. `@` on DE).
- [ ] F1–F12, navigation keys, numpad (Num Lock on/off), Print Screen,
      Pause, Menu key.
- [ ] Windows key and Alt+Tab reach the target on Windows and X11 hosts.
- [ ] Ctrl+Alt+Del via the toolbar button opens the target's security screen.
- [ ] BIOS: Del/F2/F12 at boot via the Keys › BIOS menu.
- [ ] Mac host → Windows target with *Mac → PC* mapping: ⌘C copies.
- [ ] Release shortcut (Right Ctrl / Ctrl+Option) and holding Escape release
      control; a quick Escape tap reaches the target.
- [ ] Alt+Tab away from the app while holding Shift → Shift is not stuck on
      the target.
- [ ] Quit the app while holding keys → nothing stuck on the target.
- [ ] Paste 2 000 characters of mixed text at 115200 and at 9600 baud; text
      arrives intact; *Stop* cancels mid-way without stuck modifiers.
- [ ] On-screen keyboard with sticky modifiers.
- [ ] Media keys and Power/Sleep/Wake (confirmations shown).

## Performance (record numbers)

- [ ] Cold start to window, and to first video frame (*Diagnostics*).
- [ ] Idle memory (no video) and at 1080p streaming.
- [ ] CPU at 1080p30 MJPEG and 1080p60 raw.
- [ ] Glass-to-glass latency: film a stopwatch on the target and the
      app window with a phone at 240 fps; compare with the target's own
      monitor.
