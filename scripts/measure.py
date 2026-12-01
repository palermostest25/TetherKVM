#!/usr/bin/env python3
"""Measure start-up time, memory and per-thread CPU of DezKVM Desktop (Linux).

Usage: scripts/measure.py <binary> [--demo] [--seconds N]

Per-thread CPU is reported so the simulator's own work (the demo capture
source JPEG-encodes frames inside the `video-capture` thread) can be told
apart from the application's real work. Requires an X server ($DISPLAY).
"""
import os
import re
import subprocess
import sys
import tempfile
import time

HZ = os.sysconf("SC_CLK_TCK")


def thread_times(pid):
    out = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/stat") as f:
                s = f.read()
            name = s[s.index("(") + 1 : s.rindex(")")]
            fields = s[s.rindex(")") + 2 :].split()
            out[(tid, name)] = (int(fields[11]) + int(fields[12])) / HZ
        except (FileNotFoundError, ProcessLookupError, ValueError):
            pass
    return out


def rss_mb(pid):
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024
    return 0.0


def main():
    binary = sys.argv[1]
    demo = "--demo" in sys.argv
    secs = 12
    if "--seconds" in sys.argv:
        secs = int(sys.argv[sys.argv.index("--seconds") + 1])
    env = dict(os.environ)
    tmp = tempfile.mkdtemp()
    env["XDG_CONFIG_HOME"] = tmp + "/cfg"
    env["XDG_DATA_HOME"] = tmp + "/data"
    args = [binary, "--exit-after", str(secs + 4)] + (["--demo"] if demo else [])
    t0 = time.monotonic()
    p = subprocess.Popen(args, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    time.sleep(4)
    rss_start = rss_mb(p.pid)
    a = thread_times(p.pid)
    ta = time.monotonic()
    rss_samples = []
    for _ in range(secs):
        time.sleep(1)
        rss_samples.append(rss_mb(p.pid))
    b = thread_times(p.pid)
    tb = time.monotonic()
    log, _ = p.communicate(timeout=30)
    span = tb - ta
    window = re.search(r"first window frame presented (\d+) ms", log)
    frame = re.search(r"first video frame displayed (\d+) ms", log)
    print(f"mode: {'demo (simulated devices)' if demo else 'no devices (idle)'}")
    print(f"first window frame: {window.group(1) if window else '?'} ms after process start")
    if demo:
        print(f"first video frame:  {frame.group(1) if frame else '?'} ms after process start")
    print(f"RSS at 4 s: {rss_start:.1f} MiB; during sampling: min {min(rss_samples):.1f} / max {max(rss_samples):.1f} MiB")
    total = 0.0
    rows = []
    for k, v in b.items():
        d = v - a.get(k, 0.0)
        total += d
        rows.append((d / span * 100, k[1]))
    rows.sort(reverse=True)
    print(f"CPU over {span:.1f} s: total {total / span * 100:.1f}% of one core")
    for pct, name in rows[:8]:
        if pct >= 0.05:
            print(f"   {name:<18} {pct:6.1f}%")


if __name__ == "__main__":
    main()
