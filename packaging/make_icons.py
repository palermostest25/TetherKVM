"""Generate the application icon set (PNG, ICO, ICNS) with Pillow.

Run: python3 packaging/make_icons.py   (from the desktop/ directory)
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent.parent / "app" / "assets"
S = 1024
SS = 4  # supersampling factor


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def make(size=S):
    n = size * SS
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    # Diagonal gradient background.
    top, bottom = (40, 110, 255), (88, 44, 214)
    grad = Image.new("RGBA", (n, n))
    gd = ImageDraw.Draw(grad)
    for y in range(n):
        gd.line([(0, y), (n, y)], fill=lerp(top, bottom, y / n) + (255,))
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([int(n * 0.06), int(n * 0.06), int(n * 0.94), int(n * 0.94)], radius=int(n * 0.21), fill=255)
    img.paste(grad, (0, 0), mask)
    d = ImageDraw.Draw(img)
    w = int(n * 0.035)
    # Monitor.
    x0, y0, x1, y1 = n * 0.22, n * 0.24, n * 0.78, n * 0.64
    d.rounded_rectangle([x0, y0, x1, y1], radius=int(n * 0.05), outline=(255, 255, 255, 255), width=w)
    # Stand.
    d.rounded_rectangle([n * 0.46, y1, n * 0.54, n * 0.72], radius=int(n * 0.01), fill=(255, 255, 255, 255))
    d.rounded_rectangle([n * 0.36, n * 0.71, n * 0.64, n * 0.75], radius=int(n * 0.02), fill=(255, 255, 255, 255))
    # Pointer arrow inside the screen.
    cx, cy, sc = n * 0.43, n * 0.33, n * 0.0034
    arrow = [(0, 0), (0, 62), (16, 48), (27, 72), (38, 67), (27, 44), (48, 44)]
    pts = [(cx + x * sc, cy + y * sc) for x, y in arrow]
    d.polygon(pts, fill=(120, 230, 255, 255))
    # USB plug glyph at the bottom right.
    px, py = n * 0.63, n * 0.79
    d.rounded_rectangle([px, py, px + n * 0.12, py + n * 0.055], radius=int(n * 0.012), fill=(255, 255, 255, 230))
    d.rectangle([px + n * 0.025, py + n * 0.018, px + n * 0.04, py + n * 0.037], fill=(70, 80, 230, 255))
    d.rectangle([px + n * 0.08, py + n * 0.018, px + n * 0.095, py + n * 0.037], fill=(70, 80, 230, 255))
    return img.resize((size, size), Image.LANCZOS)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    base = make(S)
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    for s in sizes:
        base.resize((s, s), Image.LANCZOS).save(OUT / f"icon-{s}.png")
    base.save(OUT / "icon.ico", sizes=[(s, s) for s in [16, 24, 32, 48, 64, 128, 256]])
    base.save(OUT / "icon.icns")
    print("icons written to", OUT)


if __name__ == "__main__":
    main()
