#!/usr/bin/env bash
# Second GUI end-to-end scenario (simulated devices): relative mouse mode
# with pointer capture, screenshot and recording shortcuts.
# Usage: scripts/e2e-demo-relative.sh [path/to/dezkvm-desktop]
set -euo pipefail
BIN=${1:-target/release/dezkvm-desktop}
WORK=$(mktemp -d)
trap 'kill $XVFB_PID 2>/dev/null || true; rm -rf "$WORK"' EXIT
export DISPLAY=${E2E_DISPLAY:-:98}
Xvfb "$DISPLAY" -screen 0 1600x1000x24 >/dev/null 2>&1 &
XVFB_PID=$!
sleep 1
export XDG_CONFIG_HOME="$WORK/cfg" XDG_DATA_HOME="$WORK/data"
cat > "$WORK/settings.toml" <<TOML
[mouse]
mode = "Relative"
sensitivity = 1.0
[general]
screenshot_dir = "$WORK/shots"
recording_dir = "$WORK/rec"
TOML
REPORT="$WORK/report.txt"
"$BIN" --demo --settings "$WORK/settings.toml" --demo-report "$REPORT" --exit-after 16 >"$WORK/app.log" 2>&1 &
APP=$!
for _ in $(seq 1 50); do
  WID=$(xdotool search --name "DezKVM Desktop" 2>/dev/null | head -1 || true)
  [ -n "${WID:-}" ] && break
  sleep 0.2
done
sleep 2.5
xdotool windowfocus "$WID"
sleep 0.3
# Screenshot and a 2 s recording while not controlling.
xdotool key ctrl+shift+s
sleep 0.5
xdotool key ctrl+shift+r
sleep 2.5
xdotool key ctrl+shift+r
sleep 0.8
# Relative mode: click captures (no click is forwarded), then move right/down.
xdotool mousemove 640 400 click 1
sleep 0.5
for _ in $(seq 1 10); do xdotool mousemove_relative -- 20 10; sleep 0.03; done
sleep 0.5
xdotool key Control_R
sleep 0.3
wait $APP || true
cat "$REPORT"
fail=0
cx=$(sed -n 's/cursor_x=\([0-9.]*\)/\1/p' "$REPORT"); cy=$(sed -n 's/cursor_y=\([0-9.]*\)/\1/p' "$REPORT")
python3 - "$cx" "$cy" <<'PY' || fail=1
import sys
x, y = float(sys.argv[1]), float(sys.argv[2])
# Simulated target starts at (960, 540); 10 x (20, 10) pixels of raw motion
# must move it by exactly (200, 100) (no lost or duplicated events).
ok = abs(x - 1160) <= 10 and abs(y - 640) <= 10
print(f"relative motion moved the target cursor to ({x:.0f}, {y:.0f}):", "ok" if ok else "FAIL")
sys.exit(0 if ok else 1)
PY
grep -q "clicks=0" "$REPORT" && echo "ok: capture click not forwarded in relative mode" || { echo "FAIL: click forwarded"; fail=1; }
ls "$WORK"/shots/*.png >/dev/null 2>&1 && echo "ok: screenshot written" || { echo "FAIL: no screenshot"; fail=1; }
AVI=$(ls "$WORK"/rec/*.avi 2>/dev/null | head -1 || true)
if [ -n "$AVI" ] && [ "$(head -c 4 "$AVI")" = "RIFF" ] && [ "$(stat -c %s "$AVI")" -gt 20000 ]; then echo "ok: recording written ($(stat -c %s "$AVI") bytes)"; else echo "FAIL: no recording"; fail=1; fi
grep -E "capture started|released" "$WORK/app.log" || true
exit $fail
