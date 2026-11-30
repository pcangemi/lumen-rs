"""Baseline-aligned French typography for raster video frames."""

import functools
from pathlib import Path
import unicodedata

from PIL import Image, ImageDraw, ImageFont


@functools.lru_cache(maxsize=128)
def font(size: int, display: bool = False, italic: bool = False) -> ImageFont.FreeTypeFont:
    index = (1 if display else 0) + (2 if italic else 0)
    if italic:
        suffix = "-BoldOblique" if display else "-Oblique"
    else:
        suffix = "-Bold" if display else ""
    candidates = [
        ("/System/Library/Fonts/HelveticaNeue.ttc", index),
        (f"/usr/share/fonts/truetype/dejavu/DejaVuSans{suffix}.ttf", 0),
    ]
    for path, index in candidates:
        if Path(path).exists():
            return ImageFont.truetype(path, size, index=index)
    raise RuntimeError("Install Helvetica Neue or DejaVu Sans fonts")


def text(image: Image.Image, xy: tuple[int, int], value: str, size: int = 40,
         color: tuple = (244, 241, 234), display: bool = False,
         spacing: float = 0, italic: bool = False) -> None:
    """Place cap height at y; accents rise above it and descenders fall below it.

    Each glyph, including tracked glyphs, shares the same baseline. Using the
    glyph's individual ink-top anchor would push accented capitals downward.
    NFC also keeps a decomposed accent attached when tracking is requested.
    """
    value = unicodedata.normalize("NFC", value)
    draw = ImageDraw.Draw(image)
    face = font(size, display, italic)
    x, cap_y = xy
    baseline = cap_y - face.getbbox("H", anchor="ls")[1]
    if spacing:
        for character in value:
            draw.text((round(x), baseline), character, font=face, fill=color, anchor="ls")
            x += draw.textlength(character, font=face) + spacing
    else:
        draw.text((x, baseline), value, font=face, fill=color, anchor="ls")


def headline(image: Image.Image, xy: tuple[int, int], value: str,
             size: int = 280, color: tuple = (244, 241, 234), width: int = 960) -> None:
    """Fit a large display line by font size, without distorting the glyphs."""
    while font(size, True).getlength(value) > width and size > 24:
        size -= 1
    text(image, xy, value, size, color, display=True)
