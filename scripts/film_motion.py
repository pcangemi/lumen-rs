"""Kinetic type and short spatial transitions for the Lumen technology film."""

import functools
import math
import unicodedata

from PIL import Image, ImageDraw

from film_typography import font, text


def clamp(value: float) -> float:
    return min(1.0, max(0.0, value))


def snap(value: float) -> float:
    """A fast arrival with a brief, smooth settling tail."""
    return 1.0 - (1.0 - clamp(value)) ** 4


@functools.lru_cache(maxsize=128)
def type_stamp(value: str, size: int, color: tuple, italic: bool, tracking: float):
    value = unicodedata.normalize("NFC", value)
    face = font(size, True, italic)
    width = sum(face.getlength(c) for c in value) + tracking * (len(value) - 1)
    top = face.getbbox(value, anchor="ls")[1]
    cap_height = -face.getbbox("H", anchor="ls")[1]
    padding = math.ceil(size * 0.22)
    baseline = padding + max(cap_height, -top)
    cap_y = baseline - cap_height
    stamp = Image.new("RGBA", (math.ceil(width) + padding * 2, baseline + size // 2))
    text(stamp, (padding, cap_y), value, size, color, True, tracking, italic)
    return stamp, padding, cap_y


def kinetic(image: Image.Image, xy: tuple, value: str, size: int, color: tuple,
            frame: float, *, delay: int = 0, italic: bool = False,
            tracking: float = -3, axis: str = "y", distance: int = 180,
            duration: int = 13) -> None:
    """Reveal baseline-aligned type through a mask, with short exposure blur."""
    if frame < delay:
        return
    stamp, padding, cap_y = type_stamp(value, size, color, italic, tracking)
    x, y = xy
    t = (frame - delay) / duration
    if t >= 1:
        image.paste(stamp, (round(x - padding), round(y - cap_y)), stamp)
        return
    mask_box = (max(0, round(x - padding)), max(0, round(y - size * 0.32)),
                min(image.width, round(x - padding + stamp.width)),
                min(image.height, round(y - cap_y + stamp.height)))
    exposures = []
    for shutter in (-0.25, 0, 0.25):
        shift = round(distance * (1 - snap((frame - delay + shutter) / duration)))
        layer = Image.new("RGBA", image.size)
        destination = (round(x - padding + (shift if axis == "x" else 0)),
                       round(y - cap_y + (shift if axis == "y" else 0)))
        layer.paste(stamp, destination)
        visible = layer.crop(mask_box)
        result = image.copy()
        result.paste(visible, mask_box[:2], visible)
        exposures.append(result)
    image.paste(Image.blend(Image.blend(exposures[0], exposures[1], 0.5), exposures[2], 1 / 3))


def spatial_transition(previous: Image.Image, current: Image.Image,
                       progress: float, kind: str, accent: tuple) -> Image.Image:
    """Move image planes; blending only integrates the short shutter exposure."""
    if progress <= 0:
        return previous.copy()
    if progress >= 1:
        return current.copy()
    width, height = current.size

    def exposure(t: float) -> Image.Image:
        t = clamp(t)
        p = t * t * (3 - 2 * t)
        result = Image.new("RGB", current.size, accent)
        if kind == "split":
            result.paste(current)
            shift = round(width * p / 2)
            result.paste(previous.crop((0, 0, width // 2, height)), (-shift, 0))
            result.paste(previous.crop((width // 2, 0, width, height)), (width // 2 + shift, 0))
        elif kind == "blades":
            result.paste(previous)
            for index in range(4):
                left, right = index * width // 4, (index + 1) * width // 4
                q = snap(clamp(t * 1.3 - index * 0.1))
                shift = round(height * (1 - q)) * (-1 if index % 2 else 1)
                panel = current.crop((left, 0, right, height))
                result.paste(panel, (left, shift))
        elif kind == "shutter":
            result.paste(previous)
            for index in range(5):
                top, bottom = index * height // 5, (index + 1) * height // 5
                q = snap(clamp(t * 1.2 - index * 0.05))
                shift = round(width * (1 - q)) * (-1 if index % 2 else 1)
                result.paste(current.crop((0, top, width, bottom)), (shift, top))
        else:
            shift = round(width * p)
            result.paste(previous, (-shift, 0))
            result.paste(current, (width - shift, 0))
            ImageDraw.Draw(result).rectangle((width - shift - 7, 0, width - shift + 7, height), fill=accent)
        return result

    first, middle, last = (exposure(progress + offset) for offset in (-0.022, 0, 0.022))
    return Image.blend(Image.blend(first, middle, 0.5), last, 1 / 3)
