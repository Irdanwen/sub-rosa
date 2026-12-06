#!/usr/bin/env python3
"""Regenerate every Sub Rosa app icon from the rose mark (lot D6b).

The rose is drawn, not traced: rose-mark.svg (twelve crescent petals) and
rose-mark-small.svg (the six-petal cut for small sizes) are each one path in a
"0 0 24 24" box, built from circles by boolean operations. This script reads
their `d`, rasterizes it with Pillow (supersampled, even-odd per contour) and
writes, keeping each existing file's pixel size:

  - the full-bleed squares: icons/*.png, Square*Logo, StoreLogo, the iOS
    AppIcon sets (icons/ios and gen/apple, no alpha), the Watch icon, the
    website favicon and the Office add-in icons;
  - icon.icns (through icons/icon.iconset and `iconutil`, macOS only) and
    icon.ico (one frame per size);
  - Android: legacy squircle and round launchers, the adaptive foreground
    (the rose alone, inside the 66dp safe zone) and its background colour;
  - the menu bar template (black rose on transparent).

The themed dock icons are made afterwards by themed/_src/generate.py, which
reads the 1024 frame of icon.icns: the rose keeps its cream (#FDE3DE) so that
script's recolouring still finds it.

Below SMALL_BELOW pixels of rose, the six-petal cut is drawn: twelve petals
turn to noise there.

Usage:  python3 generate.py   (requires Pillow; run from anywhere)
"""

import re
import shutil
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw

HERE = Path(__file__).resolve().parent
ICONS = HERE.parent  # src-tauri/icons
TAURI = ICONS.parent
REPO = TAURI.parent

ROSE = (0xFD, 0xE3, 0xDE)  # the cream themed/_src/generate.py recolours
BG_TOP = (0x2B, 0x16, 0x21)  # aubergine, lit from above
BG_BOTTOM = (0x15, 0x0A, 0x10)
ANDROID_BG = "#1F0F18"  # the gradient's middle, for the adaptive background
MARK = 0.62  # rose width over a full-bleed square's side
SMALL_BELOW = 28  # px of rose under which the six-petal cut is drawn


def read_path(name: str) -> list[list[tuple[float, float]]]:
    """The contours of a mark, cubics flattened, in the 24 box."""
    d = re.search(r'\sd="([^"]+)"', (HERE / name).read_text()).group(1)
    tokens = re.findall(r"[MLCQZ]|-?\d*\.?\d+(?:e-?\d+)?", d)
    contours, cur, i, cmd, pen = [], [], 0, None, (0.0, 0.0)
    nums = lambda n: [float(tokens[i + k]) for k in range(n)]
    while i < len(tokens):
        if tokens[i] in "MLCQZ":
            cmd = tokens[i]
            i += 1
            if cmd == "Z":
                if cur:
                    contours.append(cur)
                cur = []
                continue
        if cmd == "M":
            x, y = nums(2); i += 2
            if cur:
                contours.append(cur)
            cur, pen = [(x, y)], (x, y)
        elif cmd == "L":
            x, y = nums(2); i += 2
            cur.append((x, y)); pen = (x, y)
        elif cmd == "C":
            x1, y1, x2, y2, x, y = nums(6); i += 6
            x0, y0 = pen
            for s in range(1, 17):
                t = s / 16; u = 1 - t
                cur.append((u**3 * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t**3 * x,
                            u**3 * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t**3 * y))
            pen = (x, y)
        elif cmd == "Q":
            x1, y1, x, y = nums(4); i += 4
            x0, y0 = pen
            for s in range(1, 13):
                t = s / 12; u = 1 - t
                cur.append((u * u * x0 + 2 * u * t * x1 + t * t * x, u * u * y0 + 2 * u * t * y1 + t * t * y))
            pen = (x, y)
        else:
            raise SystemExit(f"unexpected path data near {tokens[i]!r}")
    if cur:
        contours.append(cur)
    return contours


LARGE = read_path("rose-mark.svg")
SMALL = read_path("rose-mark-small.svg")


def rose_mask(size: int, box: float, x0: float, y0: float) -> Image.Image:
    """An L mask of `size`², the rose drawn `box` px wide from (x0, y0)."""
    ss = 8 if size <= 128 else 4
    contours = SMALL if box < SMALL_BELOW else LARGE
    k = box / 24 * ss
    big = Image.new("1", (size * ss, size * ss), 0)
    for c in contours:
        layer = Image.new("1", big.size, 0)
        ImageDraw.Draw(layer).polygon([(x0 * ss + x * k, y0 * ss + y * k) for x, y in c], fill=1)
        big = ImageChops.logical_xor(big, layer)
    return big.convert("L").resize((size, size), Image.Resampling.BOX)


def gradient(size: int) -> Image.Image:
    col = Image.new("RGB", (1, size))
    for y in range(size):
        t = y / max(1, size - 1)
        col.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(BG_TOP, BG_BOTTOM)))
    return col.resize((size, size), Image.Resampling.NEAREST)


def full_bleed(size: int, mark: float = MARK) -> Image.Image:
    """The opaque square: gradient, rose centred."""
    im = gradient(size).convert("RGBA")
    box = size * mark
    im.paste(Image.new("RGBA", (size, size), ROSE + (255,)), (0, 0), rose_mask(size, box, (size - box) / 2, (size - box) / 2))
    return im


def shaped(size: int, inset: float, radius: float, mark: float) -> Image.Image:
    """The rose tile clipped to a rounded square (radius 0.5 = a circle), on transparent."""
    body = size * (1 - 2 * inset)
    tile = full_bleed(size, mark * body / size)
    ss = 4
    clip = Image.new("L", (size * ss, size * ss), 0)
    o, r = size * inset * ss, body * radius * ss
    ImageDraw.Draw(clip).rounded_rectangle((o, o, o + body * ss - 1, o + body * ss - 1), radius=r, fill=255)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(tile, (0, 0), clip.resize((size, size), Image.Resampling.BOX))
    return out


def save(im: Image.Image, path: Path, rgb: bool = False) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    (im.convert("RGB") if rgb else im).save(path, optimize=True)
    print("wrote", path.relative_to(REPO), im.size[0])


def same_size(path: Path) -> int:
    with Image.open(path) as im:
        return im.size[0]


def main() -> None:
    # Full-bleed squares, each at its existing size.
    squares = [p for p in ICONS.glob("*.png") if p.name != "tray-icon-template.png"]
    squares += [REPO / "website/public/rose.png"]
    squares += sorted((REPO / "office-addins/public/office").glob("icon-*.png"))
    for p in squares:
        save(full_bleed(same_size(p)), p)
    # iOS: opaque, no alpha channel (App Store rejects one).
    for folder in (ICONS / "ios", TAURI / "gen/apple/Assets.xcassets/AppIcon.appiconset",
                   TAURI / "gen/apple/Watch/Assets.xcassets/AppIcon.appiconset"):
        for p in sorted(folder.glob("*.png")):
            save(full_bleed(same_size(p)), p, rgb=True)
    # macOS: the iconset, then the icns from it.
    iconset = ICONS / "icon.iconset"
    for p in sorted(iconset.glob("*.png")):
        save(full_bleed(same_size(p)), p)
    if shutil.which("iconutil"):
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(ICONS / "icon.icns")], check=True)
        print("wrote", (ICONS / "icon.icns").relative_to(REPO))
    else:
        print("iconutil missing (macOS only): icon.icns not rebuilt", file=sys.stderr)
    # Windows: one frame per size, each drawn at its size.
    sizes = [16, 24, 32, 48, 64, 256]
    frames = [full_bleed(s) for s in sizes]
    frames[-1].save(ICONS / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    print("wrote", (ICONS / "icon.ico").relative_to(REPO), sizes)
    # Android, in both trees.
    for res in (ICONS / "android", TAURI / "gen/android/app/src/main/res"):
        for p in sorted(res.glob("mipmap-*/ic_launcher*.png")):
            n = same_size(p)
            if p.name == "ic_launcher_foreground.png":
                # 108dp canvas, 72dp shown: the rose takes MARK of what is shown.
                fg = Image.new("RGBA", (n, n), (0, 0, 0, 0))
                box = n * 72 / 108 * MARK
                fg.paste(Image.new("RGBA", (n, n), ROSE + (255,)), (0, 0), rose_mask(n, box, (n - box) / 2, (n - box) / 2))
                save(fg, p)
            elif p.name == "ic_launcher_round.png":
                save(shaped(n, 1 / 24, 0.5, MARK), p)
            else:
                save(shaped(n, 1 / 12, 0.18, MARK), p)
        bg = res / "values/ic_launcher_background.xml"
        bg.write_text('<?xml version="1.0" encoding="utf-8"?>\n<resources>\n'
                      f'  <color name="ic_launcher_background">{ANDROID_BG}</color>\n</resources>\n')
        print("wrote", bg.relative_to(REPO))
    # Menu bar: a template image, black rose on transparent, 22pt at 2x.
    tray = ICONS / "tray-icon-template.png"
    n = same_size(tray)
    box = n * 0.7
    t = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    t.paste(Image.new("RGBA", (n, n), (0, 0, 0, 255)), (0, 0), rose_mask(n, box, (n - box) / 2, (n - box) / 2))
    save(t, tray)


if __name__ == "__main__":
    main()
