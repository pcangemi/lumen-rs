#!/usr/bin/env python3
"""Edit real Lumen captures into a French 4:5 product film; no generated scene imagery.

Requires Pillow, NumPy and FFmpeg. Run capture_demo first. Source renders retain
their display transform; editing adds framing, typography and camera-like crops.
"""

from __future__ import annotations

import argparse
import io
import json
import math
from pathlib import Path
import subprocess
import wave
import shutil
import zipfile

import numpy as np
from PIL import Image, ImageDraw

from film_typography import font, headline, text

WIDTH, HEIGHT, FPS = 1080, 1350, 30
DURATION = 30
CUTS = [0, 72, 108, 216, 252, 468, 540, 612, 666, 720, 828, 900]
INK = (19, 20, 18)
PAPER = (244, 241, 233)
ORANGE = (255, 91, 48)
MUTED = (181, 184, 176)
ROOT = Path(__file__).resolve().parents[1]
VIDEO_METADATA = (
    "h264_metadata=colour_primaries=1:transfer_characteristics=1:"
    "matrix_coefficients=1:video_full_range_flag=0:sample_aspect_ratio=1/1"
)


def ease(value: float) -> float:
    value = min(1.0, max(0.0, value))
    return value * value * (3.0 - 2.0 * value)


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


def base(color: tuple = INK) -> Image.Image:
    return Image.new("RGB", (WIDTH, HEIGHT), color)


def fill(image: Image.Image, rect: tuple, color: tuple) -> None:
    ImageDraw.Draw(image).rectangle(rect, fill=color)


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
    def __init__(self, directory: Path, proof: bool = False, capture_directory: Path | None = None):
        self.directory = directory
        self.capture_directory = capture_directory or ROOT / "renders/promo"
        self.proof = proof
        self.day = self.load("renders/interior-daylight-exposure.png", "renders/interior.png")
        final = self.capture_directory / "apartment-final.png"
        if not proof and not final.exists():
            raise FileNotFoundError("Run capture_demo before composing the final film")
        self.night = Image.open(final if final.exists() else ROOT / "renders/interior-neon.png").convert("RGB")
        self.glass = self.load("renders/sculpture-detail.png")
        self.neon = self.load("renders/neon-detail.png")
        self.clips = {}
        self.proof_ui = {}
        self.samples = 512
        self.bounces = 50
        manifest = self.capture_directory / "capture.json"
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
            key = (name, index)
            if key not in self.proof_ui:
                result = subprocess.run([
                    "ffmpeg", "-hide_banner", "-loglevel", "error", "-ss", str(index / FPS),
                    "-i", str(self.capture_directory / f"{name}.mp4"), "-frames:v", "1",
                    "-f", "image2pipe", "-c:v", "png", "pipe:1",
                ], check=True, stdout=subprocess.PIPE)
                self.proof_ui[key] = Image.open(io.BytesIO(result.stdout)).convert("RGB")
            return self.proof_ui[key]
        if name not in self.clips:
            self.clips[name] = Clip(self.capture_directory / f"{name}.mp4")
        return self.clips[name].get(index)

    @staticmethod
    def viewport(frame: Image.Image) -> Image.Image:
        # Exact image rectangle drawn by the existing 1280 x 820 native viewer.
        return frame.crop((24, 158, 984, 698))

    def frame(self, shot: int, local: int) -> Image.Image:
        length = CUTS[shot + 1] - CUTS[shot]
        progress = local / max(1, length - 1)
        drift = ease(progress)
        image = base()
        if shot == 0:
            # A poster composition, with three image cuts under a stable headline.
            image = base(ORANGE)
            if local < 18:
                source = self.glass
                center = (0.53, 0.48)
                zoom = 1.03
            elif local < 36:
                source = self.day
                center = (0.42, 0.83)
                zoom = 1.45
            else:
                source = self.night
                center = (0.53, 0.55)
                zoom = 1.0 + drift * 0.018
            image.paste(crop_fill(source, (1080, 742), zoom, center), (0, 300))
            fill(image, (0, 1042, 1080, 1350), PAPER)
            headline(image, (52, 56), "PARIS.", 320, INK)
            headline(image, (52, 1068), "EN RUST.", 280, INK)

        elif shot == 1:
            headline(image, (48, 332), "LUMEN", 430)
            text(image, (56, 708), "Mon moteur de rendu 3D.", 51)
            image.paste(crop_fill(self.night, (1080, 380), 1.1, (0.52, 0.55)), (0, 970))

        elif shot == 2:
            image = base(PAPER)
            headline(image, (52, 72), "BOUGER", 276, INK)
            frame = self.ui("navigation", min(179, round(progress * 179)))
            if local < 36:
                image.paste(frame.resize((1080, 692), Image.Resampling.LANCZOS), (0, 346))
                text(image, (56, 1120), "Choisir son point de vue.", 48, INK)
            else:
                image.paste(crop_fill(self.viewport(frame), (1080, 1020), 1.0,
                                      (0.54, 0.52)), (0, 280))
                fill(image, (0, 1170, 1080, 1350), INK)
                text(image, (56, 1188), "Nuage de points", 48)
            text(image, (56, 1244), "Parcours automatisé · séquence accélérée", 28,
                 INK if local < 36 else MUTED)

        elif shot == 3:
            image = base(ORANGE)
            headline(image, (52, 460), "ARRÊT.", 346, INK)
            text(image, (56, 823), "Le rendu reprend.", 52, INK)

        elif shot == 4:
            headline(image, (52, 66), "ÇA CALCULE.", 236)
            frame = self.ui("progressive", min(329, round(progress * 329)))
            if local < 30:
                image.paste(frame.resize((1080, 692), Image.Resampling.LANCZOS), (0, 328))
            else:
                # Leave room below the baseline for the capital cedilla in ÇA.
                image.paste(crop_fill(self.viewport(frame), (1080, 844), 1.0,
                                      (0.53, 0.53)), (0, 312))
            if local < 90:
                detail = "Illumination globale · Réflexions"
            elif local < 180:
                detail = "BVH + MIS · Calcul sur Metal"
            else:
                detail = f"{self.samples} échantillons / pixel"
            text(image, (56, 1196), detail, 39)
            text(image, (56, 1244), "Rendu accéléré · Débruitage OIDN", 28, MUTED)

        elif shot == 5:
            image.paste(crop_fill(self.neon, (1080, 940), 1.0 + drift * 0.07,
                                  (0.46 + drift * 0.025, 0.46)), (0, 0))
            headline(image, (52, 1020), "ÉMISSION", 242)
            text(image, (56, 1230), "Le néon éclaire la pièce.", 34)

        elif shot == 6:
            image = base(PAPER)
            image.paste(crop_fill(self.glass, (1080, 940), 1.04 + drift * 0.06,
                                  (0.535, 0.48)), (0, 0))
            headline(image, (52, 1050), "RÉFRACTION", 246, INK)
            text(image, (56, 1244), "La lumière traverse le verre.", 34, INK)

        elif shot in (7, 8):
            day = shot == 7
            image = base(PAPER if day else INK)
            headline(image, (52, 65), "JOUR" if day else "NUIT", 288, INK if day else PAPER)
            image.paste(crop_fill(self.day if day else self.night, (1080, 1030),
                                  1.02 + drift * 0.015, (0.50 if day else 0.54, 0.53)), (0, 320))

        elif shot == 9:
            image = base(PAPER)
            headline(image, (52, 65), "C’EST DE", 208, INK)
            headline(image, (52, 237), "LA 3D.", 208, INK)
            # Preserve the entire finished landscape composition for the final reveal.
            image.paste(self.night.resize((1080, 608), Image.Resampling.LANCZOS), (0, 460))
            text(image, (56, 1145), f"{self.samples} échantillons par pixel.", 44, INK)
            text(image, (56, 1230), "Rendu final · 1920 × 1080", 37, INK)

        else:
            image = base(ORANGE)
            headline(image, (48, 140), "LUMEN", 430, INK)
            text(image, (56, 560), "Rust × Metal", 60, INK)
            text(image, (56, 700), "Pierre Cangemi", 48, INK)
            text(image, (56, 780), "github.com/pcangemi/lumen-rs", 38, INK)
            text(image, (56, 1106), "Modèles : SolidXperts · Eric Chadwick / Wayfair", 26, INK)
            text(image, (56, 1154), "vinish.dev · Poly Haven · tevy.dev", 26, INK)
            text(image, (56, 1202), "Crédits, licences et adaptations dans le dépôt", 26, INK)
            text(image, (56, 1250), "assets/CREDITS.md", 26, INK)
        return image

    def close(self):
        for clip in self.clips.values():
            clip.close()


def make_score(path: Path) -> None:
    """Original 100 BPM instrumental, with edit accents aligned to the cut grid."""
    rate = 48000
    count = (DURATION + 3) * rate
    audio = np.zeros((count, 2), dtype=np.float32)
    rng = np.random.default_rng(711)
    beat = 0.6

    def place(start, signal, amplitude, pan=0.0):
        begin = round(start * rate)
        count = min(len(signal), len(audio) - begin)
        if begin < 0 or count <= 0:
            return
        gains = np.array([math.sqrt((1 - pan) / 2), math.sqrt((1 + pan) / 2)])
        audio[begin:begin + count] += signal[:count, None] * gains * amplitude

    def note(start, midi, duration, amplitude, pan=0.0, pad=False):
        t = np.arange(round(duration * rate), dtype=np.float32) / rate
        frequency = 440 * 2 ** ((midi - 69) / 12)
        if pad:
            envelope = np.minimum(t / 0.5, 1) * np.minimum((duration - t) / 1.2, 1)
        else:
            envelope = (1 - np.exp(-t * 170)) * np.exp(-t / 0.7)
        signal = (np.sin(2 * np.pi * frequency * t)
                  + 0.19 * np.sin(2 * np.pi * frequency * 2.002 * t)
                  + 0.055 * np.sin(2 * np.pi * frequency * 3.005 * t)) * envelope
        place(start, signal, amplitude, pan)

    # Spacious minor-seventh voicings, a muted bass and dry syncopated plucks.
    chords = [[45, 52, 55, 59, 60], [41, 48, 52, 55, 57],
              [48, 55, 59, 62, 64], [43, 50, 55, 57, 59]]
    for bar in range(7):
        start = bar * beat * 8
        chord = chords[bar % 4]
        if start >= DURATION:
            break
        for index, midi in enumerate(chord[1:]):
            note(start, midi, 5.7, 0.016, (index - 1.5) * 0.25, True)
        for offset in [0, 1.5, 3, 4, 5.5, 7]:
            note(start + offset * beat, chord[0] - 12, 0.85, 0.12)
        for step, offset in enumerate([0.5, 2, 3.5, 4.5, 6, 7]):
            note(start + offset * beat, chord[1 + step % 4] + 12, 2.0, 0.047,
                 -0.30 if step % 2 else 0.30)

    for index in range(int(DURATION / beat)):
        start = index * beat
        # Short low drum, with a continuous phase sweep to avoid clicks.
        t = np.arange(round(0.24 * rate), dtype=np.float32) / rate
        phase = 2 * np.pi * (46 * t + 70 * 0.028 * (1 - np.exp(-t / 0.028)))
        kick = np.sin(phase) * np.exp(-t * 17) * (1 - np.exp(-t * 900))
        place(start, kick, 0.22 if index % 4 == 0 else 0.13)
        if index % 2:
            t = np.arange(round(0.12 * rate), dtype=np.float32) / rate
            noise = rng.normal(0, 1, len(t)).astype(np.float32)
            brush = np.convolve(noise, np.ones(7) / 7, mode="same")
            brush *= np.exp(-t * 40) * (1 - np.exp(-t * 1500))
            place(start, brush, 0.10, 0.12)
        for offset in [0, 0.5]:
            t = np.arange(round(0.055 * rate), dtype=np.float32) / rate
            noise = rng.normal(0, 1, len(t)).astype(np.float32)
            high = noise - np.convolve(noise, np.ones(9) / 9, mode="same")
            hat = high * np.exp(-t * 90) * (1 - np.exp(-t * 1700))
            place(start + offset * beat, hat, 0.014, -0.4 if offset else 0.4)

    # One gentle sweep introduces the tile reveal. The rest of the cuts stay dry.
    t = np.arange(round(0.28 * rate), dtype=np.float32) / rate
    noise = rng.normal(0, 1, len(t)).astype(np.float32)
    sweep = np.convolve(noise, np.ones(18) / 18, mode="same") * np.sin(np.pi * t / 0.28) ** 2
    place(8.3, sweep, 0.035)
    dry = audio.copy()
    for delay, gain in [(0.30, 0.085), (0.60, 0.045)]:
        offset = round(delay * rate)
        audio[offset:] += dry[:-offset, ::-1] * gain
    audio = audio[:DURATION * rate]
    audio[:480] *= np.linspace(0, 1, 480)[:, None]
    tail = round(0.8 * rate)
    audio[-tail:] *= np.linspace(1, 0, tail)[:, None]
    audio *= 0.80 / max(float(np.max(np.abs(audio))), 1e-8)
    with wave.open(str(path), "wb") as output:
        output.setnchannels(2)
        output.setsampwidth(2)
        output.setframerate(rate)
        output.writeframes((np.clip(audio, -1, 1) * 32767).astype("<i2").tobytes())


def proofs(film: Film) -> None:
    sheet = Image.new("RGB", (1080, 1014), INK)
    for shot in range(len(CUTS) - 1):
        local = (CUTS[shot + 1] - CUTS[shot]) // 2
        frame = film.frame(shot, local)
        frame.save(film.directory / f"layout-{shot + 1:02d}.jpg", quality=95)
        sheet.paste(frame.resize((270, 338), Image.Resampling.LANCZOS),
                    ((shot % 4) * 270, (shot // 4) * 338))
    sheet.save(film.directory / "layout-contact-sheet.jpg", quality=95)
    proof = base(PAPER)
    for row, display in enumerate((True, False)):
        y = 160 + row * 540
        face = font(130, display)
        baseline = y - face.getbbox("H", anchor="ls")[1]
        ImageDraw.Draw(proof).line((56, baseline, 1024, baseline), fill=ORANGE, width=2)
        text(proof, (56, y), "E É È Ê A À C Ç", 130, INK, display)
        text(proof, (56, y + 240), "LUMIÈRE · ÉMISSION", 76, INK, display, spacing=3)
    proof.save(film.directory / "accent-proof.png")


def tile_reveal(previous: Image.Image, current: Image.Image, progress: float) -> Image.Image:
    """One center-out transition echoes the renderer's real tile progression."""
    result = previous.copy()
    cells = sorted(((x, y) for y in range(10) for x in range(8)),
                   key=lambda p: (p[0] - 3.5) ** 2 + (p[1] - 4.5) ** 2)
    for x, y in cells[:round(ease(progress) * len(cells))]:
        rect = (x * 135, y * 135, (x + 1) * 135, (y + 1) * 135)
        result.paste(current.crop(rect), rect[:2])
    return result


def encode(film: Film) -> None:
    output = film.directory
    for name in ["apartment-final.png", "capture.json"]:
        source = film.capture_directory / name
        target = output / name
        if source.resolve() != target.resolve():
            shutil.copy2(source, target)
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
                print(f"Composing shot {shot + 1}/{len(CUTS) - 1}", flush=True)
            frame = film.frame(shot, local)
            if hold is not None and shot == 4 and local < 12:
                frame = tile_reveal(hold, frame, local / 11)
            encoder.stdin.write(frame.tobytes())
            previous = frame
            if local == (CUTS[shot + 1] - CUTS[shot]) // 2:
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
        "-af", "loudnorm=I=-16:TP=-1.5:LRA=7", "-c:a", "aac", "-b:a", "192k",
        "-ar", "48000", "-t", str(DURATION), "-movflags", "+faststart",
        "-metadata", "title=Lumen — Paris en Rust",
        "-metadata", "artist=Pierre Cangemi",
        str(output / "lumen-linkedin-fr.mp4"),
    ], check=True)
    film.frame(0, 54).save(output / "lumen-cover.png")
    manifest = {
        "video": "lumen-linkedin-fr.mp4", "silent_video": silent.name,
        "final_still": "apartment-final.png", "cover": "lumen-cover.png",
        "width": WIDTH, "height": HEIGHT, "fps": FPS, "duration_seconds": DURATION,
        "revision": 2, "art_direction": "Architectural type poster; bold condensed type, hard cuts, black/ivory/orange",
        "typography": "Shared baselines, NFC normalization, no tracked eyebrow labels",
        "language": "French", "soundtrack": "Original procedural instrumental; no third-party recordings",
        "capture": "Actual Lumen UI and renderer; scripted navigation; nonuniform render time-lapse",
        "final_image": "Full HD path trace with Open Image Denoise; raw PNG and linear EXR retained",
        "chapters": ["Paris in Rust", "Lumen", "Point-cloud navigation", "Stop moving",
                     "Progressive rendering", "Emission", "Refraction", "Day", "Night",
                     "Final image", "Project credits"],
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
    parser.add_argument("--directory", type=Path, default=ROOT / "renders/promo/v2")
    parser.add_argument("--capture-directory", type=Path, default=ROOT / "renders/promo")
    parser.add_argument("--proof", action="store_true", help="Render a contact sheet and accent proof without encoding a film")
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    film = Film(args.directory, args.proof, args.capture_directory)
    if args.proof:
        proofs(film)
    else:
        encode(film)


if __name__ == "__main__":
    main()
