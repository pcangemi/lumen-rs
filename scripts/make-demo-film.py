#!/usr/bin/env python3
"""Edit real Lumen captures into a French 4:5 product film; no generated scene imagery.

Requires Pillow, NumPy and FFmpeg. Run capture_demo first. Source renders retain
their display transform; editing adds framing, typography and camera-like crops.
"""

from __future__ import annotations

import argparse
import functools
import io
import json
import math
from pathlib import Path
import subprocess
import wave
import zipfile

import numpy as np
from PIL import Image, ImageDraw, ImageFont

WIDTH, HEIGHT, FPS = 1080, 1350, 30
DURATION = 42
CUTS = [0, 126, 306, 636, 771, 936, 1170, 1260]
INK = (17, 20, 19)
PAPER = (244, 239, 229)
GOLD = (196, 172, 128)
MUTED = (160, 166, 157)
ROOT = Path(__file__).resolve().parents[1]
VIDEO_METADATA = (
    "h264_metadata=colour_primaries=1:transfer_characteristics=1:"
    "matrix_coefficients=1:video_full_range_flag=0:sample_aspect_ratio=1/1"
)


def ease(value: float) -> float:
    value = min(1.0, max(0.0, value))
    return value * value * (3.0 - 2.0 * value)


@functools.lru_cache(maxsize=64)
def font(size: int, serif: bool = False) -> ImageFont.FreeTypeFont:
    candidates = (
        ["/System/Library/Fonts/Supplemental/Baskerville.ttc",
         "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"]
        if serif else
        ["/System/Library/Fonts/Supplemental/Arial.ttf",
         "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]
    )
    for path in candidates:
        if Path(path).exists():
            return ImageFont.truetype(path, size)
    raise RuntimeError("Install Baskerville/Arial or DejaVu fonts")


def text(image: Image.Image, xy: tuple[int, int], value: str, size: int = 30,
         color: tuple = PAPER, serif: bool = False, spacing: int = 0) -> None:
    draw = ImageDraw.Draw(image)
    face = font(size, serif)
    x, y = xy
    if spacing:
        for character in value:
            draw.text((round(x), y), character, font=face, fill=color, anchor="lt")
            x += draw.textlength(character, font=face) + spacing
    else:
        draw.text((x, y), value, font=face, fill=color, anchor="lt")


def lines(image: Image.Image, x: int, y: int, values: list[str], size: int = 80,
          leading: int = 88, color: tuple = PAPER, serif: bool = True) -> None:
    for i, value in enumerate(values):
        text(image, (x, y + leading * i), value, size, color, serif)


def crop_fill(source: Image.Image, size: tuple[int, int], zoom: float = 1.0,
              center: tuple[float, float] = (0.5, 0.5)) -> Image.Image:
    width, height = size
    source_width, source_height = source.size
    scale = max(width / source_width, height / source_height) * zoom
    crop_width, crop_height = width / scale, height / scale
    x = min(source_width - crop_width, max(0.0, center[0] * source_width - crop_width / 2))
    y = min(source_height - crop_height, max(0.0, center[1] * source_height - crop_height / 2))
    return source.resize(size, Image.Resampling.LANCZOS,
                         box=(x, y, x + crop_width, y + crop_height))


def gradient(image: Image.Image, start: float, end: float, reverse: bool = False) -> Image.Image:
    alpha = np.linspace(start, end, image.height, dtype=np.float32)
    if reverse:
        alpha = alpha[::-1]
    mask = Image.fromarray(np.repeat((alpha * 255).astype(np.uint8)[:, None], image.width, 1))
    overlay = Image.new("RGB", image.size, INK)
    return Image.composite(overlay, image, mask)


def base() -> Image.Image:
    return Image.new("RGB", (WIDTH, HEIGHT), INK)


def brand(image: Image.Image, section: str, light: bool = False) -> None:
    color = INK if light else PAPER
    text(image, (64, 66), "LUMEN", 27, color, spacing=8)
    draw = ImageDraw.Draw(image)
    draw.line((64, 121, 1016, 121), fill=(100, 100, 88) if light else (61, 65, 59))
    right = 1016 - draw.textlength(section, font=font(20))
    text(image, (round(right), 71), section, 20, color)


def footer(image: Image.Image, label: str) -> None:
    text(image, (64, 1286), label, 24, MUTED)


class Clip:
    """Decode sequentially without retaining an entire uncompressed clip in RAM."""

    def __init__(self, path: Path):
        self.path = path
        self.process = subprocess.Popen([
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-i", str(path),
            "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
        ], stdout=subprocess.PIPE)
        self.index = -1
        self.image = None

    def get(self, index: int) -> Image.Image:
        if index < self.index:
            raise ValueError("Capture frames must be read in order")
        count = 1280 * 820 * 3
        while self.index < index:
            data = self.process.stdout.read(count)
            if len(data) != count:
                raise RuntimeError(f"Incomplete frame {self.index + 1}: {self.path}")
            self.image = Image.frombytes("RGB", (1280, 820), data)
            self.index += 1
        return self.image

    def close(self):
        self.process.stdout.close()
        if self.process.poll() is None:
            self.process.terminate()
        self.process.wait()


class Film:
    def __init__(self, directory: Path, proof: bool = False):
        self.directory = directory
        self.proof = proof
        self.day = self.load("renders/interior-daylight-exposure.png", "renders/interior.png")
        final = directory / "apartment-final.png"
        if not proof and not final.exists():
            raise FileNotFoundError("Run capture_demo before composing the final film")
        self.night = Image.open(final if final.exists() else ROOT / "renders/interior-neon.png").convert("RGB")
        self.glass = self.load("renders/sculpture-detail.png")
        self.neon = self.load("renders/neon-detail.png")
        self.clips = {}
        self.proof_ui = None
        self.samples = 512
        self.bounces = 50
        manifest = directory / "capture.json"
        if manifest.exists():
            capture = json.loads(manifest.read_text())
            self.samples = capture["samples"]
            self.bounces = capture["bounces"]
            if not proof and (
                capture["scene"] != "interior-neon"
                or capture["fps"] != FPS
                or (capture["ui_width"], capture["ui_height"]) != (1280, 820)
                or (capture["navigation_frames"], capture["progressive_frames"]) != (180, 330)
            ):
                raise ValueError("This edit requires the standard interior-neon demo capture")
        elif not proof:
            raise FileNotFoundError("Missing completed capture.json; wait for capture_demo to finish")

    @staticmethod
    def load(path: str, fallback: str | None = None) -> Image.Image:
        source = ROOT / path
        if not source.exists() and fallback:
            source = ROOT / fallback
        return Image.open(source).convert("RGB")

    def ui(self, name: str, index: int) -> Image.Image:
        if self.proof:
            if self.proof_ui is None:
                path = self.directory / "navigation-check.png"
                if path.exists():
                    self.proof_ui = Image.open(path).convert("RGB")
                elif (self.directory / "navigation.mp4").exists():
                    result = subprocess.run([
                        "ffmpeg", "-hide_banner", "-loglevel", "error", "-ss", "2",
                        "-i", str(self.directory / "navigation.mp4"), "-frames:v", "1",
                        "-f", "image2pipe", "-c:v", "png", "pipe:1",
                    ], check=True, stdout=subprocess.PIPE)
                    self.proof_ui = Image.open(io.BytesIO(result.stdout)).convert("RGB")
                else:
                    self.proof_ui = self.load("renders/navigation-preview.png")
            return self.proof_ui
        if name not in self.clips:
            self.clips[name] = Clip(self.directory / f"{name}.mp4")
        return self.clips[name].get(index)

    def frame(self, shot: int, local: int) -> Image.Image:
        length = CUTS[shot + 1] - CUTS[shot]
        progress = local / max(1, length - 1)
        drift = ease(progress)
        image = base()
        if shot == 0:
            image = crop_fill(self.night, (WIDTH, HEIGHT), 1.02 + 0.04 * drift,
                              (0.54 + drift * 0.015, 0.5))
            image = gradient(image, 0.10, 0.88)
            brand(image, "UN APPARTEMENT PARISIEN")
            offset = round(24 * (1.0 - ease(local / 30)))
            text(image, (64, 716 + offset), "LA LUMIÈRE SE CALCULE.", 21, GOLD, spacing=3)
            lines(image, 58, 780 + offset, ["Paris,", "en lumière."], 112, 112)
            lines(image, 66, 1067 + offset,
                  ["Un appartement en 3D.", "Un moteur de rendu écrit en Rust."],
                  29, 43, PAPER, False)
            footer(image, "IMAGES CALCULÉES AVEC LUMEN")

        elif shot in (1, 2):
            navigating = shot == 1
            brand(image, "01 / EXPLORER" if navigating else "02 / CALCULER")
            title = ["Se déplacer.", "Choisir son angle."] if navigating else ["S’arrêter.", "Le rendu s’affine."]
            lines(image, 60, 177, title, 82, 88)
            clip_name = "navigation" if navigating else "progressive"
            limit = 179 if navigating else 329
            frame = self.ui(clip_name, min(limit, local))
            panel = frame.resize((1008, 646), Image.Resampling.LANCZOS)
            image.paste(panel, (36, 408))
            ImageDraw.Draw(image).rectangle((35, 407, 1044, 1054), outline=(60, 65, 61), width=1)
            if navigating:
                text(image, (64, 1103), "Un nuage de points pour explorer la scène.", 36)
                text(image, (64, 1157), "Le rendu final reprend à l’arrêt.", 34, MUTED)
                footer(image, "INTERFACE LUMEN · PARCOURS AUTOMATISÉ")
            else:
                text(image, (64, 1103), "La lumière rebondit. L’image se précise.", 36)
                if local < 120:
                    detail = "Illumination globale · Réflexions · Réfraction"
                elif local < 240:
                    detail = "BVH + MIS · Calcul GPU sur Metal"
                else:
                    detail = f"{self.samples} échantillons / pixel · {self.bounces} rebonds maximum"
                text(image, (64, 1157), detail, 34, MUTED)
                footer(image, "SÉQUENCE ACCÉLÉRÉE · DÉBRUITAGE OIDN")

        elif shot == 3:
            brand(image, "03 / MATIÈRES")
            lines(image, 60, 177, ["Le détail", "change tout."], 82, 88)
            # Two real detail renders, reframed without changing their materials or lighting.
            neon = crop_fill(self.neon, (952, 312), 1.0 + drift * 0.025, (0.5, 0.49))
            image.paste(neon, (64, 400))
            glass = crop_fill(self.glass, (952, 432), 1.05 + drift * 0.06, (0.52, 0.57))
            image.paste(glass, (64, 732))
            text(image, (85, 423), "NÉON ÉMISSIF", 18, INK, spacing=2)
            text(image, (85, 1098), "VERRE RÉFRACTIF", 19, PAPER, spacing=2)
            footer(image, "GÉOMÉTRIE DÉTAILLÉE · LUMIÈRE TRACÉE")

        elif shot == 4:
            brand(image, "04 / AMBIANCES")
            text(image, (60, 168), "Un lieu. Deux lumières.", 70, PAPER, True)
            day = crop_fill(self.day, (952, 510), 1.0 + drift * 0.018, (0.5, 0.5))
            night = crop_fill(self.night, (952, 510), 1.025 - drift * 0.018, (0.5, 0.5))
            image.paste(day, (64, 262))
            image.paste(night, (64, 794))
            # Dark restrained labels, placed over the image instead of adding interface chrome.
            draw = ImageDraw.Draw(image)
            draw.rectangle((82, 282, 198, 325), fill=INK)
            draw.rectangle((82, 814, 198, 857), fill=INK)
            text(image, (99, 294), "JOUR", 19, PAPER, spacing=3)
            text(image, (99, 826), "NUIT", 19, PAPER, spacing=3)

        elif shot == 5:
            brand(image, "05 / LE RENDU FINAL")
            lines(image, 60, 190, ["La lumière", "fait le lieu."], 93, 97)
            hero = crop_fill(self.night, (1080, 608), 1.0 + drift * 0.025, (0.51, 0.51))
            image.paste(hero, (0, 466))
            text(image, (64, 1128), f"1920 × 1080 · {self.samples} échantillons / pixel", 35)
            text(image, (64, 1182), "Path tracing sur Metal · Débruitage OIDN", 32, MUTED)
            footer(image, "UN APPARTEMENT PARISIEN, CALCULÉ RAYON PAR RAYON.")

        else:
            image = Image.new("RGB", (WIDTH, HEIGHT), PAPER)
            brand(image, "RUST × METAL", light=True)
            draw = ImageDraw.Draw(image)
            draw.line((64, 427, 64 + round(172 * ease(local / 22)), 427), fill=(156, 125, 78), width=3)
            text(image, (57, 493), "LUMEN", 130, INK, spacing=8)
            lines(image, 65, 683, ["Un moteur de rendu.", "Une autre façon de voir."],
                  43, 58, INK, True)
            lines(image, 66, 867,
                  ["Modèles : SolidXperts · Eric Chadwick / Wayfair",
                   "vinish.dev · Poly Haven · tevy.dev",
                   "Sources, licences et adaptations : assets/CREDITS.md"],
                  21, 34, (87, 92, 84), False)
            text(image, (66, 1119), "PIERRE CANGEMI", 23, INK, spacing=3)
            text(image, (66, 1174), "github.com/pcangemi/lumen-rs", 29, (87, 92, 84))
        return image

    def close(self):
        for clip in self.clips.values():
            clip.close()


def make_score(path: Path) -> None:
    """Compose an original quiet instrumental from oscillators, with no sample library."""
    rate = 48000
    count = int((DURATION + 3) * rate)
    audio = np.zeros((count, 2), dtype=np.float32)
    rng = np.random.default_rng(711)

    def add_note(start, midi, duration, amplitude, pan=0.0, pad=False):
        start_index = round(start * rate)
        size = min(round(duration * rate), count - start_index)
        t = np.arange(size, dtype=np.float32) / rate
        frequency = 440.0 * 2 ** ((midi - 69) / 12)
        if pad:
            envelope = np.minimum(t / 1.3, 1) * np.minimum((duration - t) / 2.2, 1)
            signal = (np.sin(2 * np.pi * frequency * t) * 0.7
                      + np.sin(2 * np.pi * frequency * 1.0017 * t + 0.7) * 0.3
                      + np.sin(4 * np.pi * frequency * t) * 0.09) * envelope
        else:
            envelope = (1 - np.exp(-t * 120)) * np.exp(-t / 1.4)
            signal = (np.sin(2 * np.pi * frequency * t)
                      + 0.28 * np.sin(2 * np.pi * frequency * 2.001 * t) * np.exp(-t * 1.7)
                      + 0.07 * np.sin(2 * np.pi * frequency * 3.006 * t) * np.exp(-t * 3)) * envelope
        gains = np.array([math.sqrt((1 - pan) / 2), math.sqrt((1 + pan) / 2)])
        audio[start_index:start_index + size] += signal[:, None] * gains * amplitude

    # D minor add9, B-flat major7, F major9, C suspended/add9; spacious voicings.
    chords = [[50, 57, 60, 64, 65], [46, 53, 57, 60, 65],
              [41, 53, 57, 60, 67], [48, 55, 62, 64, 67]]
    beat = 60 / 76
    phrase = beat * 8
    for bar in range(7):
        start = bar * phrase
        chord = chords[bar % 4]
        for index, note in enumerate(chord[:4]):
            add_note(start, note, phrase + 2.3, 0.014, (index - 1.5) * 0.25, pad=True)
        for step, note_index in enumerate([1, 3, 4, 2, 3, 4]):
            onset = start + 0.4 + step * beat
            if onset < 39:
                add_note(onset, chord[note_index] + 12, 4.5, 0.053,
                         float(rng.uniform(-0.45, 0.45)))
        add_note(start + 0.1, chord[0] - 12, 5.5, 0.049, 0, pad=True)

    # A quiet final resolution follows the end card.
    for index, note in enumerate([50, 57, 60, 64, 69]):
        add_note(38.95 + index * 0.08, note, 5, 0.040, (index - 2) * 0.12)
    dry = audio.copy()
    for delay, gain in [(0.19, 0.17), (0.37, 0.13), (0.61, 0.10), (0.89, 0.07)]:
        offset = round(delay * rate)
        audio[offset:] += dry[:-offset, ::-1] * gain
    audio = audio[:DURATION * rate]
    fade_in = min(round(1.3 * rate), len(audio))
    fade_out = round(2.3 * rate)
    audio[:fade_in] *= np.linspace(0, 1, fade_in)[:, None]
    audio[-fade_out:] *= np.linspace(1, 0, fade_out)[:, None]
    peak = np.max(np.abs(audio))
    audio *= 0.72 / max(float(peak), 1e-8)
    pcm = (np.clip(audio, -1, 1) * 32767).astype("<i2")
    with wave.open(str(path), "wb") as output:
        output.setnchannels(2)
        output.setsampwidth(2)
        output.setframerate(rate)
        output.writeframes(pcm.tobytes())


def proofs(film: Film) -> None:
    previews = []
    for shot, local in [(0, 85), (1, 80), (2, 130), (3, 60), (4, 75), (5, 140), (6, 50)]:
        frame = film.frame(shot, local)
        frame.save(film.directory / f"layout-{shot + 1}.jpg", quality=94)
        previews.append(frame.resize((270, 338), Image.Resampling.LANCZOS))
    sheet = Image.new("RGB", (1080, 676), INK)
    for index, frame in enumerate(previews):
        sheet.paste(frame, ((index % 4) * 270, (index // 4) * 338))
    sheet.save(film.directory / "layout-contact-sheet.jpg", quality=94)


def encode(film: Film) -> None:
    output = film.directory
    silent = output / "lumen-linkedin-fr-silent.mp4"
    encoder = subprocess.Popen([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo",
        "-pixel_format", "rgb24", "-video_size", f"{WIDTH}x{HEIGHT}",
        "-framerate", str(FPS), "-i", "pipe:0", "-an", "-c:v", "libx264",
        "-preset", "slow", "-crf", "18", "-pix_fmt", "yuv420p",
        "-vf", "scale=in_range=full:out_range=tv:out_color_matrix=bt709",
        "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709",
        "-bsf:v", VIDEO_METADATA,
        "-movflags", "+faststart", str(silent),
    ], stdin=subprocess.PIPE)
    previous = None
    hold = None
    last_shot = -1
    try:
        for frame_index in range(CUTS[-1]):
            shot = next(i for i in range(len(CUTS) - 1) if CUTS[i] <= frame_index < CUTS[i + 1])
            local = frame_index - CUTS[shot]
            if shot != last_shot:
                hold = previous.copy() if previous else None
                last_shot = shot
                print(f"Composing chapter {shot + 1}/7", flush=True)
            frame = film.frame(shot, local)
            if hold is not None and local < 15:
                frame = Image.blend(hold, frame, ease(local / 14))
            if frame_index < 12:
                frame = Image.blend(base(), frame, ease(frame_index / 11))
            encoder.stdin.write(frame.tobytes())
            previous = frame
            if frame_index in (90, 240, 500, 695, 855, 1080, 1230):
                frame.save(output / f"review-{frame_index:04d}.jpg", quality=95)
        encoder.stdin.close()
        if encoder.wait() != 0:
            raise RuntimeError("FFmpeg film encoder failed")
    finally:
        if not encoder.stdin.closed:
            encoder.stdin.close()
        encoder.wait()
        film.close()

    score = output / "original-score.wav"
    make_score(score)
    subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", str(silent),
        "-i", str(score), "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy",
        "-af", "loudnorm=I=-18:TP=-1.5:LRA=7", "-c:a", "aac", "-b:a", "192k",
        "-ar", "48000", "-t", str(DURATION), "-movflags", "+faststart",
        "-metadata", "title=Lumen — Paris, en lumière",
        "-metadata", "artist=Pierre Cangemi",
        str(output / "lumen-linkedin-fr.mp4"),
    ], check=True)
    film.frame(5, 140).save(output / "lumen-cover.png")
    manifest = {
        "video": "lumen-linkedin-fr.mp4", "silent_video": silent.name,
        "final_still": "apartment-final.png", "cover": "lumen-cover.png",
        "width": WIDTH, "height": HEIGHT, "fps": FPS, "duration_seconds": DURATION,
        "language": "French", "soundtrack": "Original procedural instrumental; no third-party recordings",
        "capture": "Actual Lumen UI and renderer; scripted navigation; nonuniform render time-lapse",
        "final_image": "Full HD path trace with Open Image Denoise; raw PNG and linear EXR retained",
        "chapters": ["Apartment introduction", "Point-cloud navigation", "Progressive rendering",
                     "Neon and glass details", "Day and night", "Final image", "Project credits"],
    }
    (output / "film.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (output / "media-credits.txt").write_text(
        "Lumen apartment film — asset credits\n\n"
        "Renderer, original scene work, edit and original procedural score: Pierre Cangemi.\n"
        "Real renderer output. Scripted navigation and accelerated progressive capture.\n\n"
        "Full sources, licenses and modifications:\n"
        "https://github.com/pcangemi/lumen-rs/blob/main/assets/CREDITS.md\n\n"
        "Chinese Guardian Lions — SolidXperts — CC BY-NC 4.0.\n"
        "Scan repaired, rescaled and rendered as clear glass.\n"
        "https://sketchfab.com/3d-models/chinese-guardian-lions-c981456846cc49f59cfa92553b7a7506\n"
        "https://creativecommons.org/licenses/by-nc/4.0/\n\n"
        "GlamVelvetSofa — Eric Chadwick, copyright 2021 Wayfair, LLC — CC BY 4.0.\n"
        "Converted to OBJ; upholstery material adapted.\n"
        "https://github.com/KhronosGroup/glTF-Sample-Assets/tree/main/Models/GlamVelvetSofa\n"
        "https://creativecommons.org/licenses/by/4.0/\n\n"
        "Rattan Pendant Light, Juliet Balcony and Wrought Iron Balcony — vinish.dev — CC BY 4.0.\n"
        "Converted and adapted; rattan shell replaced with physical strands.\n"
        "https://vinish.dev/free-3d-models/ceiling-lights-and-chandeliers\n"
        "https://vinish.dev/free-3d-models/balconies-and-railings\n\n"
        "Additional furniture, plants, textures and HDR photography — Poly Haven — CC0.\n"
        "https://polyhaven.com\n"
        "Floor Lamp — tevy.dev — CC0. https://tevy.dev/models/floor-lamp\n"
        "Water Lilies (1906) — Claude Monet — public-domain reproduction.\n"
        "https://www.artic.edu/artworks/16568/water-lilies\n\n"
        "These assets retain their individual licenses; the engine's MIT license does not replace them.\n"
        "Keep the credit link with the film when sharing.\n"
    )
    with zipfile.ZipFile(output / "lumen-linkedin-package.zip", "w", zipfile.ZIP_STORED) as package:
        for name in ["lumen-linkedin-fr.mp4", "lumen-linkedin-fr-silent.mp4",
                     "apartment-final.png", "lumen-cover.png", "media-credits.txt",
                     "film.json", "capture.json"]:
            package.write(output / name, name)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, default=ROOT / "renders/promo")
    parser.add_argument("--proof", action="store_true", help="Check layouts before the capture finishes")
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    film = Film(args.directory, args.proof)
    if args.proof:
        proofs(film)
    else:
        encode(film)


if __name__ == "__main__":
    main()
