#!/usr/bin/env bash
# Automated GUI end-to-end test in demo mode (simulated CH9329 + simulated
# capture card). Drives the real application window with xdotool under
# Xvfb and checks what the simulated target received.
#
# This exercises: window/GPU startup, click-to-capture, keyboard forwarding,
# absolute mouse mapping (letterboxing, toolbar offset), button state,
# release shortcut, hold-Escape release, and that input stops reaching the
# target after release. It does NOT replace real-hardware validation.
#
# Usage: scripts/e2e-demo.sh [path/to/dezkvm-desktop]
set -euo pipefail
BIN=${1:-target/release/dezkvm-desktop}
WORK=$(mktemp -d)
trap 'kill $XVFB_PID 2>/dev/null || true; rm -rf "$WORK"' EXIT
export DISPLAY=${E2E_DISPLAY:-:97}
Xvfb "$DISPLAY" -screen 0 1600x1000x24 >/dev/null 2>&1 &
XVFB_PID=$!
sleep 1
export XDG_CONFIG_HOME="$WORK/cfg" XDG_DATA_HOME="$WORK/data"
REPORT="$WORK/report.txt"
"$BIN" --demo --demo-report "$REPORT" --exit-after 24 >"$WORK/app.log" 2>&1 &
APP=$!
for _ in $(seq 1 50); do
  WID=$(xdotool search --name "DezKVM Desktop" 2>/dev/null | head -1 || true)
  [ -n "${WID:-}" ] && break
  sleep 0.2
done
[ -n "${WID:-}" ] || { echo "window did not appear"; cat "$WORK/app.log"; exit 1; }
sleep 2.5
xdotool windowfocus "$WID"
sleep 0.3
# 1. Click the middle of the video: captures and clicks on the target.
xdotool mousemove 640 400 click 1
sleep 0.6
# 2. Type text (forwarded as HID key reports).
xdotool type --delay 30 "abc 123"
sleep 0.3
# 3. Absolute pointer: move near the top-left of the picture and hold the button.
xdotool mousemove 64 100 mousedown 1
sleep 0.5
xdotool mouseup 1
sleep 0.3
# 4. Hold Escape: releases capture, Escape itself is not sent.
xdotool keydown Escape
sleep 1.3
xdotool keyup Escape
sleep 0.4
# 5. Typing after release must not reach the target.
xdotool type --delay 30 "zzz"
sleep 0.3
# 6. Capture again and release with Right Ctrl.
xdotool mousemove 640 400 click 1
sleep 0.5
xdotool type --delay 30 "x"
xdotool key Control_R
sleep 0.4
xdotool type --delay 30 "qqq"
sleep 0.3
# 7. Focus loss while a key is held: start a second window, capture again,
#    hold Shift, switch focus to the other window. Shift must be released on
#    the target and control released.
XDG_CONFIG_HOME="$WORK/cfg2" "$BIN" --demo --session other --exit-after 8 >/dev/null 2>&1 &
OTHER=$!
for _ in $(seq 1 50); do
  WID2=$(xdotool search --name "DezKVM Desktop — other" 2>/dev/null | head -1 || true)
  [ -n "${WID2:-}" ] && break
  sleep 0.2
done
xdotool windowfocus "$WID"
sleep 0.3
xdotool mousemove 640 400 click 1
sleep 0.4
xdotool keydown shift_l
sleep 0.3
xdotool windowfocus "$WID2"
sleep 0.5
xdotool keyup shift_l
sleep 0.3
kill $OTHER 2>/dev/null || true
wait $APP || true
echo "---- report"
cat "$REPORT"
fail=0
check() { if ! grep -q "$1" "$REPORT"; then echo "FAIL: expected $1"; fail=1; else echo "ok: $1"; fi; }
check 'typed="abc 123x"'
check 'buttons=0'
check 'modifiers=0'
check 'keys=\[0, 0, 0, 0, 0, 0\]'
check 'clicks=4'
grep -q "capture released: focus lost" "$WORK/app.log" && echo "ok: focus loss released control" || { echo "FAIL: no release on focus loss"; fail=1; }
grep -q "capture released: held Escape" "$WORK/app.log" || grep -q "capture released: release shortcut" "$WORK/app.log" || { echo "FAIL: no release in log"; fail=1; }
# Cursor: x=64 on a 1280-wide letterboxed 16:9 picture -> ~96 px of 1920.
cx=$(sed -n 's/cursor_x=\([0-9.]*\)/\1/p' "$REPORT"); cy=$(sed -n 's/cursor_y=\([0-9.]*\)/\1/p' "$REPORT")
echo "cursor after last capture click: $cx,$cy"
grep "capture" "$WORK/app.log" || true
exit $fail
