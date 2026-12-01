#!/usr/bin/env python3
"""Generate third-party licence notices from `cargo metadata`.

Writes:
  THIRD_PARTY_LICENSES.md        summary table (embedded in the About tab)
  THIRD_PARTY_LICENSES_FULL.txt  full licence/notice texts of every crate
                                 (shipped next to the executable in packages)

Run from the desktop/ directory:  python3 scripts/gen-licenses.py
"""
import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENSE_FILE_HINTS = ("license", "licence", "copying", "notice", "ofl.txt", "ufl.txt", "copyright")


def main() -> int:
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT
        )
    )
    workspace = set(meta["workspace_members"])
    # Only packages reachable from the application (all platforms).
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    app_id = next(p["id"] for p in meta["packages"] if p["name"] == "dezkvm-desktop")
    reachable, stack = set(), [app_id]
    while stack:
        pid = stack.pop()
        if pid in reachable:
            continue
        reachable.add(pid)
        for dep in nodes[pid]["deps"]:
            kinds = [k.get("kind") for k in dep.get("dep_kinds", [])]
            if all(k == "dev" for k in kinds) and kinds:
                continue
            stack.append(dep["pkg"])
    pkgs = sorted(
        (p for p in meta["packages"] if p["id"] in reachable and p["id"] not in workspace),
        key=lambda p: (p["name"], p["version"]),
    )
    by_license = defaultdict(list)
    for p in pkgs:
        by_license[p.get("license") or "see crate"].append(p)

    lines = [
        "# Third-party software",
        "",
        "DezKVM Desktop is licensed under the GNU GPL v3.0 or later. It is built with the",
        f"following {len(pkgs)} open-source Rust crates (all platforms combined). The full",
        "licence texts are in THIRD_PARTY_LICENSES_FULL.txt next to the application.",
        "",
        "Design and protocol ideas: DezKVM-Go (Toby Chui, GPL-3.0) and LinkKVM (MIT).",
        "Fonts: Inter by The Inter Project Authors (SIL Open Font License 1.1,",
        "bundled in app/assets/fonts), and Ubuntu Light (Ubuntu Font Licence 1.0) and",
        "Hack (MIT / Bitstream Vera) via egui's default font set.",
        "",
    ]
    for lic in sorted(by_license):
        lines.append(f"## {lic}")
        lines.append("")
        lines.append(", ".join(f"{p['name']} {p['version']}" for p in by_license[lic]))
        lines.append("")
    (ROOT / "THIRD_PARTY_LICENSES.md").write_text("\n".join(lines), encoding="utf-8")

    full = ["DezKVM Desktop - third-party licence texts", "=" * 44, ""]
    ofl = ROOT / "app" / "assets" / "fonts" / "OFL-Inter.txt"
    if ofl.is_file():
        full += ["-" * 78, "Inter font (app/assets/fonts)  (OFL-1.1)", "https://github.com/rsms/inter", "-" * 78]
        full.append(ofl.read_text(encoding="utf-8").strip())
        full.append("")
    missing = []
    for p in pkgs:
        src = Path(p["manifest_path"]).parent
        files = sorted(
            f for f in src.iterdir() if f.is_file() and any(h in f.name.lower() for h in LICENSE_FILE_HINTS)
        )
        full.append("-" * 78)
        full.append(f"{p['name']} {p['version']}  ({p.get('license') or 'unspecified'})")
        if p.get("repository"):
            full.append(p["repository"])
        full.append("-" * 78)
        if not files:
            missing.append(p["name"])
            full.append(f"(No licence file shipped in the crate; licence expression: {p.get('license')})")
        for f in files:
            try:
                full.append(f"[{f.name}]")
                full.append(f.read_text(encoding="utf-8", errors="replace").strip())
            except OSError:
                pass
        full.append("")
    # Crates that ship no licence file still carry an SPDX expression; append
    # the standard texts once so every referenced licence is reproduced.
    appendix = {}
    for p in pkgs:
        src = Path(p["manifest_path"]).parent
        for name, key in (("LICENSE-APACHE", "Apache-2.0"), ("LICENSE-MIT", "MIT"), ("LICENSE-ZLIB", "Zlib")):
            f = src / name
            if key not in appendix and f.is_file():
                appendix[key] = f.read_text(encoding="utf-8", errors="replace").strip()
    full.append("=" * 78)
    full.append("Standard licence texts referenced above")
    full.append("=" * 78)
    for key, text in appendix.items():
        full.append(f"--- {key} ---")
        full.append(text)
        full.append("")
    (ROOT / "THIRD_PARTY_LICENSES_FULL.txt").write_text("\n".join(full), encoding="utf-8")
    print(f"{len(pkgs)} crates, {len(by_license)} licence kinds; {len(missing)} without a licence file")
    return 0


if __name__ == "__main__":
    sys.exit(main())
