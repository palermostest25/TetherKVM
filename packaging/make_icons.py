#!/usr/bin/env python3
"""Draw the TetherKVM app icon and write every size the packages need.

A screen with a pointer, tethered by a cable to a USB plug, on the app's
accent-blue tile. Run from the repository root (needs Pillow):

    python3 packaging/make_icons.py

Writes app/assets/icon-{16..1024}.png, icon.ico (Windows) and icon.icns
(macOS).
"""
import math
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "app" / "assets"
S = 4096  # drawing size; downsampled for smooth edges
TOP, BOTTOM = (0x5B, 0x9B, 0xFF), (0x2F, 0x4F, 0xE0)  # accent #4C8DFF in between
WHITE = (255, 255, 255, 255)
POINTER = (0x7D, 0xF0, 0xD0, 255)


def u(v: float) -> int:
    """Map a 0..1024 design coordinate to the drawing size."""
    return round(v * S / 1024)


def tile() -> Image.Image:
    # Vertical gradient, then cut to the macOS-style rounded tile
    # (824 px body with 100 px margins on a 1024 canvas).
    grad = Image.new("RGBA", (S, S))
    px = ImageDraw.Draw(grad)
    for y in range(S):
        t = y / (S - 1)
        c = tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM))
        px.line([(0, y), (S, y)], fill=c + (255,))
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [u(100), u(100), u(924), u(924)], radius=u(185), fill=255
    )
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    out.paste(grad, (0, 0), mask)
    return out


def bezier(p0, p1, p2, p3, n=240):
    pts = []
    for i in range(n + 1):
        t = i / n
        a, b, c, d = (1 - t) ** 3, 3 * (1 - t) ** 2 * t, 3 * (1 - t) * t**2, t**3
        pts.append((a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                    a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]))
    return pts


def thick_line(d: ImageDraw.ImageDraw, pts, width, fill):
    # Round-capped polyline: segments plus a disc at every joint.
    r = width / 2
    for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
        d.line([(x0, y0), (x1, y1)], fill=fill, width=round(width))
    for x, y in pts:
        d.ellipse([x - r, y - r, x + r, y + r], fill=fill)


def draw() -> Image.Image:
    img = tile()
    d = ImageDraw.Draw(img)
    stroke = u(46)
    # Screen.
    d.rounded_rectangle([u(232), u(236), u(792), u(612)], radius=u(56),
                        outline=WHITE, width=stroke)
    # Pointer inside the screen.
    tip = (u(452), u(330))
    arrow = [(0, 0), (0, 196), (52, 152), (92, 236), (128, 220), (90, 138), (156, 132)]
    d.polygon([(tip[0] + u(x * 0.92), tip[1] + u(y * 0.92)) for x, y in arrow], fill=POINTER)
    # Stand.
    d.rounded_rectangle([u(488), u(612), u(536), u(690)], radius=u(8), fill=WHITE)
    d.rounded_rectangle([u(392), u(676), u(632), u(722)], radius=u(23), fill=WHITE)
    # Tether: a cable from the stand's foot curving down to a USB plug.
    cable = bezier((u(608), u(699)), (u(720), u(699)), (u(700), u(812)), (u(800), u(812)))
    thick_line(d, cable, u(30), WHITE)
    # Plug: body plus a smaller metal tip with contacts.
    d.rounded_rectangle([u(788), u(774), u(858), u(850)], radius=u(14), fill=WHITE)
    d.rounded_rectangle([u(852), u(786), u(892), u(838)], radius=u(8), fill=WHITE)
    for y in (800, 818):
        d.rectangle([u(862), u(y), u(878), u(y + 8)], fill=BOTTOM + (255,))
    return img


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    big = draw()
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    images = {}
    for s in sizes:
        im = big.resize((s, s), Image.Resampling.LANCZOS)
        im.save(OUT / f"icon-{s}.png", optimize=True)
        images[s] = im
    images[256].save(OUT / "icon.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
    images[1024].save(OUT / "icon.icns")
    print("wrote", ", ".join(f"icon-{s}.png" for s in sizes), "icon.ico, icon.icns")


if __name__ == "__main__":
    main()
