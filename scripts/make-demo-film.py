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
import shutil
import zipfile

from PIL import Image, ImageDraw

from film_typography import font, text
from film_motion import kinetic, snap, spatial_transition, type_stamp
from film_score import make_score

WIDTH, HEIGHT, FPS = 1080, 1350, 30
DURATION = 28
CUTS = [0, 30, 75, 120, 210, 225, 345, 390, 465, 525, 570, 630, 735, 840]
TRANSITIONS = {1: ("shutter", 8), 2: ("push", 8), 3: ("blades", 11),
               5: ("split", 9), 6: ("push", 8), 7: ("shutter", 11),
               8: ("push", 9), 9: ("blades", 9), 10: ("shutter", 10),
               11: ("split", 12), 12: ("push", 10)}
INK = (19, 20, 18)
PAPER = (244, 241, 233)
ORANGE = (255, 91, 48)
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


def motion_title(image: Image.Image, xy: tuple, value: str, size: int,
                 frame: float, color: tuple = PAPER, *, italic: bool = False,
                 delay: int = 0, width: int = 970, axis: str = "y", duration: int = 13,
                 centered: bool = False) -> None:
    """Fit kinetic display type without stretching or changing its baseline."""
    while size > 24:
        face = font(size, True, italic)
        tracking = -size * 0.035
        advance = sum(face.getlength(c) for c in value) + tracking * (len(value) - 1)
        if advance <= width:
            break
        size -= 1
    if centered:
        stamp, padding, _ = type_stamp(value, size, color, italic, tracking)
        bounds = stamp.getchannel("A").getbbox()
        xy = (xy[0] + padding - (bounds[0] + bounds[2]) / 2, xy[1])
    kinetic(image, xy, value, size, color, frame, delay=delay, italic=italic,
            tracking=tracking, axis=axis, duration=duration)


def coupling_mark(image: Image.Image, center: tuple[float, float], frame: int) -> None:
    """A centered multiplication sign bridging the two colour fields."""
    scale = 0.82 + 0.18 * snap((frame - 3) / 12)
    half_length, half_weight = 196 * scale, 37 * scale
    # Supersample this vector mark so its diagonal edges match the type quality.
    size, supersampling = 360, 4
    mark = Image.new("RGBA", (size * supersampling, size * supersampling))
    draw = ImageDraw.Draw(mark)
    for angle in (-math.pi / 4, math.pi / 4):
        corners = [(-half_length, -half_weight), (half_length, -half_weight),
                   (half_length, half_weight), (-half_length, half_weight)]
        points = [((size / 2 + x * math.cos(angle) - y * math.sin(angle)) * supersampling,
                   (size / 2 + x * math.sin(angle) + y * math.cos(angle)) * supersampling)
                  for x, y in corners]
        draw.polygon(points, fill=INK)
    mark = mark.resize((size, size), Image.Resampling.LANCZOS)
    image.paste(mark, (round(center[0] - size / 2), round(center[1] - size / 2)), mark)


def capture_label(image: Image.Image, top: int) -> None:
    """Disclose time compression inside the footage, without a subtitle band."""
    label = "ACCÉLÉRÉ"
    width = math.ceil(font(22).getlength(label)) + 28
    left = WIDTH - 32 - width
    fill(image, (left, top, WIDTH - 32, top + 42), INK)
    text(image, (left + 14, top + 15), label, 22, PAPER)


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
            image = base(ORANGE)
            picture = crop_fill(self.night, (1080, 1035), 1.03, (0.53, 0.55))
            for column in range(3):
                arrival = snap((local + 5 - column * 2) / 18)
                offset = round(1035 * (1 - arrival))
                panel = picture.crop((column * 360, 0, (column + 1) * 360, 1035))
                image.paste(panel, (column * 360, 315 + offset))
            motion_title(image, (48, 80), "LUMEN", 250, local + 7, INK)

        elif shot == 1:
            image.paste(crop_fill(self.glass, (1080, 550), 1.0, (0.55, 0.40)), (0, 800))
            motion_title(image, (48, 205), "LA", 170, local)
            motion_title(image, (48, 400), "LUMIÈRE", 177, local, delay=3)
            motion_title(image, (48, 615), "SE CALCULE.", 150, local,
                         ORANGE, italic=True, delay=6)

        elif shot == 2:
            image = base(PAPER)
            boundary = HEIGHT // 2
            fill(image, (0, boundary, 1080, 1350), ORANGE)
            motion_title(image, (WIDTH / 2, 205), "RUST", 310, local, INK,
                         axis="x", centered=True)
            motion_title(image, (WIDTH / 2, 920), "METAL", 265, local, INK,
                         italic=True, delay=5, axis="x", centered=True)
            coupling_mark(image, (WIDTH / 2, boundary), local)

        elif shot == 3:
            frame = self.ui("navigation", min(179, round(progress * 179)))
            image = crop_fill(self.viewport(frame), (1080, 1350),
                              1.0, (0.51 + 0.05 * progress, 0.50))
            fill(image, (0, 0, 1080, 275), PAPER)
            motion_title(image, (48, 105), "EXPLORER.", 160, local, INK)
            capture_label(image, 299)

        elif shot == 4:
            image = base(ORANGE)
            motion_title(image, (45, 530), "STOP.", 318, local + 4, INK,
                         duration=6, axis="x")

        elif shot == 5:
            frame = self.ui("progressive", min(329, round(progress * 329)))
            motion_title(image, (48, 70), "PATH", 200, local)
            motion_title(image, (48, 260), "TRACING.", 190, local, ORANGE,
                         italic=True, delay=3)
            if local < 30:
                image.paste(frame.resize((1080, 692), Image.Resampling.LANCZOS), (0, 555))
            else:
                image.paste(crop_fill(self.viewport(frame), (1080, 892),
                                      1.0, (0.53, 0.53)), (0, 458))
            capture_label(image, 479)

        elif shot == 6:
            image = base(ORANGE)
            reveal = round(540 * snap(local / 12))
            fill(image, (1080 - reveal, 0, 1080, 1350), PAPER)
            motion_title(image, (48, 180), "BVH", 290, local, INK)
            motion_title(image, (380, 770), "MIS", 285, local, INK,
                         italic=True, delay=5, width=640, axis="x")

        elif shot == 7:
            image = crop_fill(self.glass, (1080, 1350),
                              1.20 - 0.14 * snap(local / 20) + 0.025 * drift, (0.55, 0.49))
            fill(image, (0, 1070, 1080, 1350), PAPER)
            motion_title(image, (48, 1150), "RÉFRACTION.", 139, local - 3, INK,
                         italic=True, axis="x")

        elif shot == 8:
            image = crop_fill(self.neon, (1080, 1350),
                              1.12 - 0.08 * snap(local / 18), (0.47, 0.49))
            fill(image, (0, 0, 1080, 270), ORANGE)
            motion_title(image, (48, 95), "ÉMISSION.", 170, local, INK)

        elif shot == 9:
            image = base(PAPER)
            image.paste(crop_fill(self.day, (1080, 1035),
                                  2.1 + drift * 0.08, (0.46, 0.85)), (0, 315))
            motion_title(image, (48, 115), "MATIÈRE.", 180, local, INK,
                         italic=True, axis="x")

        elif shot == 10:
            day = crop_fill(self.day, (1080, 1350), 1.02, (0.5, 0.53))
            night = crop_fill(self.night, (1080, 1350), 1.02, (0.54, 0.53))
            image = spatial_transition(day, night, (local - 23) / 12, "blades", ORANGE)
            fill(image, (0, 920, 1080, 1350), INK)
            motion_title(image, (48, 995), "ILLUMINATION", 123, local, PAPER)
            motion_title(image, (48, 1140), "GLOBALE.", 157, local, ORANGE,
                         italic=True, delay=3)

        elif shot == 11:
            # Let the finished image breathe after the faster technical sequence.
            image = crop_fill(self.night, (1080, 1350),
                              1.025 + drift * 0.045, (0.55 - drift * 0.025, 0.54))

        else:
            image = base(ORANGE)
            motion_title(image, (WIDTH / 2, 112), "LUMEN", 255, local, INK,
                         axis="x", centered=True)
            image.paste(self.night.resize((1080, 608), Image.Resampling.LANCZOS), (0, 400))
            text(image, (56, 1082), "Pierre Cangemi", 28, INK)
            repository = "github.com/pcangemi/lumen-rs"
            repository_x = WIDTH - 56 - math.ceil(font(24).getlength(repository))
            text(image, (repository_x, 1085), repository, 24, INK)
            text(image, (56, 1192), "Modèles : SolidXperts · Eric Chadwick / Wayfair", 22, INK)
            text(image, (56, 1232), "vinish.dev · Poly Haven · tevy.dev", 22, INK)
            credits = "Crédits et licences\nassets/CREDITS.md"
            for row, line in enumerate(credits.splitlines()):
                x = WIDTH - 56 - math.ceil(font(22).getlength(line))
                text(image, (x, 1192 + row * 40), line, 22, INK)
        return image

    def close(self):
        for clip in self.clips.values():
            clip.close()


def proofs(film: Film) -> None:
    sheet = Image.new("RGB", (1080, math.ceil((len(CUTS) - 1) / 4) * 338), INK)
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
        face = font(100, display)
        baseline = y - face.getbbox("H", anchor="ls")[1]
        ImageDraw.Draw(proof).line((56, baseline, 1024, baseline), fill=ORANGE, width=2)
        text(proof, (56, y), "E É È Ê A À C Ç", 100, INK, display)
        text(proof, (56, y + 240), "LUMIÈRE · ÉMISSION", 64, INK, display, spacing=3)
    proof.save(film.directory / "accent-proof.png")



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
            if hold is not None and shot in TRANSITIONS:
                kind, duration = TRANSITIONS[shot]
                if local < duration:
                    frame = spatial_transition(hold, frame, local / (duration - 1), kind, ORANGE)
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
    make_score(score, DURATION, CUTS, FPS)
    subprocess.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", str(silent),
        "-i", str(score), "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy",
        "-af", "loudnorm=I=-16:TP=-2.5:LRA=7", "-c:a", "aac", "-b:a", "192k",
        "-ar", "48000", "-t", str(DURATION), "-movflags", "+faststart",
        "-metadata", "title=Lumen — Code to Light",
        "-metadata", "artist=Pierre Cangemi",
        str(output / "lumen-linkedin-fr.mp4"),
    ], check=True)
    film.frame(0, 29).save(output / "lumen-cover.png")
    manifest = {
        "video": "lumen-linkedin-fr.mp4", "silent_video": silent.name,
        "final_still": "apartment-final.png", "cover": "lumen-cover.png",
        "width": WIDTH, "height": HEIGHT, "fps": FPS, "duration_seconds": DURATION,
        "revision": 4, "art_direction": "Technology fashion film; kinetic grotesk type, spatial transitions, black/ivory/orange",
        "typography": "Helvetica Neue bold and bold italic; baseline-aligned French accents; masked kinetic type",
        "language": "French", "soundtrack": "Original procedural instrumental; no third-party recordings",
        "capture": "Actual Lumen UI and renderer; scripted navigation; nonuniform render time-lapse",
        "final_image": "Full HD path trace with Open Image Denoise; raw PNG and linear EXR retained",
        "chapters": ["Lumen", "Light computation", "Rust and Metal", "Point-cloud navigation",
                     "Stop moving", "Path tracing", "BVH and MIS", "Refraction", "Emission",
                     "Materials", "Global illumination", "Final image", "Project credits"],
        "transitions": {str(k): {"kind": v[0], "frames": v[1]} for k, v in TRANSITIONS.items()},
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
    parser.add_argument("--directory", type=Path, default=ROOT / "renders/promo/v4")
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
