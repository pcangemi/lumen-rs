"""Original 120 BPM electro score and edit-synchronised transition sounds."""

import math
from pathlib import Path
import wave

import numpy as np


def make_score(path: Path, duration: int, cuts: list[int], fps: int) -> None:
    rate = 48000
    beat = 0.5
    audio = np.zeros((duration * rate, 2), dtype=np.float32)
    rng = np.random.default_rng(306)

    def place(start, signal, amplitude, pan=0.0):
        begin = round(start * rate)
        if begin < 0 or begin >= len(audio):
            return
        count = min(len(signal), len(audio) - begin)
        gains = np.array([math.sqrt((1 - pan) / 2), math.sqrt((1 + pan) / 2)])
        audio[begin:begin + count] += signal[:count, None] * gains * amplitude

    def time(length):
        return np.arange(round(length * rate), dtype=np.float32) / rate

    def high_noise(length):
        noise = rng.normal(0, 1, round(length * rate)).astype(np.float32)
        return noise - np.convolve(noise, np.ones(13) / 13, mode="same")

    # A dry four-on-the-floor pulse with a short pitched transient.
    for step in range(round(duration / beat)):
        start = step * beat
        if 7.0 <= start < 7.5 or start >= 25.0:
            continue
        t = time(0.30)
        phase = 2 * np.pi * (43 * t + 84 * 0.021 * (1 - np.exp(-t / 0.021)))
        kick = np.tanh(1.65 * np.sin(phase)) * np.exp(-t * 16)
        kick *= 1 - np.exp(-t * 1600)
        place(start, kick, 0.40)
        if step % 2:
            t = time(0.18)
            envelope = (np.exp(-t * 48)
                        + 0.65 * np.exp(-np.maximum(0, t - 0.012) * 75) * (t > 0.012)
                        + 0.35 * np.exp(-np.maximum(0, t - 0.024) * 40) * (t > 0.024))
            clap = high_noise(0.18) * envelope * (1 - np.exp(-t * 1800))
            place(start, clap, 0.085, 0.08)
        for offset in (0.5, 0.75):
            t = time(0.065 if offset == 0.75 else 0.10)
            hat = high_noise(len(t) / rate) * np.exp(-t * (85 if offset == 0.75 else 45))
            hat *= 1 - np.exp(-t * 2000)
            place(start + beat * offset, hat, 0.027 if offset == 0.5 else 0.012,
                  -0.35 if step % 2 else 0.35)

    # Harmonic, lightly saturated bass. Syncopation leaves space for each kick.
    pattern = [(0.5, 33), (1.25, 33), (2.5, 40), (3.25, 36)]
    for bar in range(13):
        for offset, midi in pattern:
            start = bar * 2.0 + offset * beat
            if 6.85 <= start < 7.5 or start >= 24.4:
                continue
            t = time(0.22)
            frequency = 440 * 2 ** ((midi - 69) / 12)
            wave_sum = sum(np.sin(2 * np.pi * frequency * harmonic * t) / harmonic ** 1.4
                           for harmonic in range(1, 7))
            envelope = (1 - np.exp(-t * 240)) * np.exp(-t * 15)
            place(start, np.tanh(1.4 * wave_sum) * envelope, 0.27)

    # Short FM chord stabs, rather than a continuous atmospheric pad.
    for bar in range(12):
        chord = (57, 60, 64, 71) if bar % 4 < 2 else (53, 57, 60, 67)
        for offset in (0.75, 2.75):
            start = bar * 2 + offset * beat
            if 6.8 <= start < 7.5:
                continue
            t = time(0.65)
            signal = np.zeros_like(t)
            for midi in chord:
                frequency = 440 * 2 ** ((midi - 69) / 12)
                modulation = 1.8 * np.exp(-t * 18) * np.sin(2 * np.pi * frequency * 2 * t)
                signal += np.sin(2 * np.pi * frequency * t + modulation)
            envelope = (1 - np.exp(-t * 900)) * np.exp(-t * 11)
            stab = signal * envelope / len(chord)
            place(start, stab, 0.17, -0.25)
            place(start + 0.1875, stab, 0.055, 0.45)
            place(start + 0.375, stab, 0.025, -0.45)

    # The same edit points drive sound accents and visible image-plane movement.
    for frame in cuts[1:-1]:
        cut = frame / fps
        t = time(0.22)
        sweep = high_noise(0.22) * np.sin(np.pi * t / 0.22) ** 2
        sweep = np.convolve(sweep, np.ones(5) / 5, mode="same")
        place(max(0, cut - 0.13), sweep, 0.13, -0.18)
        t = time(0.13)
        click = (np.sin(2 * np.pi * 1300 * t) + np.sin(2 * np.pi * 2700 * t))
        click *= np.exp(-t * 100) * (1 - np.exp(-t * 2300))
        place(cut + 0.015, click, 0.07, 0.25)

    # A deliberate stop, then a release. The closing impact decays under credits.
    begin, end = round(7.0 * rate), round(7.45 * rate)
    audio[begin:end] *= np.linspace(0.15, 0.0, end - begin)[:, None]
    t = time(2.9)
    closing = (np.sin(2 * np.pi * 55 * t) + 0.22 * np.sin(2 * np.pi * 110 * t))
    closing *= np.exp(-t * 2.5) * (1 - np.exp(-t * 1000))
    place(24.5, closing, 0.38)
    audio = np.tanh(audio * 1.15)
    audio *= 0.85 / max(float(np.max(np.abs(audio))), 1e-8)
    audio[:240] *= np.linspace(0, 1, 240)[:, None]
    tail = round(0.35 * rate)
    audio[-tail:] *= np.linspace(1, 0, tail)[:, None]
    with wave.open(str(path), "wb") as output:
        output.setnchannels(2)
        output.setsampwidth(2)
        output.setframerate(rate)
        output.writeframes((np.clip(audio, -1, 1) * 32767).astype("<i2").tobytes())
