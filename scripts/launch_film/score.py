"""Original score of the launch film: 120 BPM, two minutes, made of sums of sines and noise.

    python score.py OUT.wav

The film is cut on this score: one bar is two seconds, and `CUTS` lists the edits that get a
sound of their own. No sample and no recording is used."""

import sys
import wave

import numpy as np

RATE = 48000
BEAT = 0.5
BAR = 4 * BEAT
LENGTH = 121.0
rng = np.random.default_rng(1206)

# Sections, in seconds. The film uses the same ones.
OPEN, DROP, ROOMS, IMPORT, FURNISH, MOODS, WALK, EDIT, GRID, END = 0, 12, 20, 32, 48, 64, 78, 94, 104, 112
SILENCES = [(11.5, 12.0), (63.5, 64.0), (103.75, 104.0)]
CUTS = [12, 16, 20, 32, 36, 40, 44, 48, 52, 56, 60, 64, 78, 82, 86, 90, 94, 98, 101, 104, 108, 112]

mix = {name: np.zeros((int(LENGTH * RATE), 2), dtype=np.float32) for name in ("drums", "music", "bass", "fx")}


def seconds(length):
    return np.arange(int(length * RATE), dtype=np.float32) / RATE


def hertz(midi):
    return 440.0 * 2.0 ** ((midi - 69) / 12.0)


def place(track, start, signal, gain, pan=0.0):
    begin = int(round(start * RATE))
    if signal.ndim == 1:
        sides = np.sqrt(np.array([(1 - pan) / 2, (1 + pan) / 2], dtype=np.float32))
        signal = signal[:, None] * sides * 1.414
    begin, skip = max(begin, 0), max(-begin, 0)
    signal = signal[skip:]
    count = min(len(signal), len(mix[track]) - begin)
    if count > 0:
        mix[track][begin:begin + count] += signal[:count] * gain


def band(signal, low, high):
    """Keep a band of frequencies, with soft edges."""
    size = len(signal)
    spectrum = np.fft.rfft(signal, axis=0)
    f = np.fft.rfftfreq(size, 1 / RATE)
    shape = 1 / (1 + (np.maximum(low, 1) / np.maximum(f, 1e-3)) ** 6) / (1 + (f / high) ** 6)
    shape = np.sqrt(shape)
    return np.fft.irfft(spectrum * (shape if signal.ndim == 1 else shape[:, None]), size, axis=0).astype(np.float32)


def noise(length):
    return rng.normal(0, 1, int(length * RATE)).astype(np.float32)


def attack(t, rate=1500.0):
    return 1 - np.exp(-t * rate)


# ---------------------------------------------------------------- drums

def kick():
    t = seconds(0.42)
    phase = 2 * np.pi * (47 * t + 150 * 0.018 * (1 - np.exp(-t / 0.018)) + 60 * 0.06 * (1 - np.exp(-t / 0.06)))
    body = np.tanh(1.9 * np.sin(phase)) * np.exp(-t * 8.5)
    click = band(noise(0.42), 2500, 9000) * np.exp(-t * 420) * 0.25
    return (body + click) * attack(t, 4000)


def clap():
    t = seconds(0.40)
    bursts = sum(np.exp(-np.maximum(0, t - d) * 95) * (t >= d) for d in (0, 0.011, 0.023))
    tail = 0.55 * np.exp(-np.maximum(0, t - 0.03) * 17) * (t >= 0.03)
    left, right = (band(noise(0.40), 900, 8500) * (bursts * 0.5 + tail) for _ in range(2))
    return np.stack([left, right], 1)


def hat(open_=False):
    length = 0.26 if open_ else 0.07
    t = seconds(length)
    return band(noise(length), 7500, 16000) * np.exp(-t * (16 if open_ else 75)) * attack(t, 6000)


def snap():
    t = seconds(0.09)
    return (np.sin(2 * np.pi * 1850 * t) * np.exp(-t * 130) + band(noise(0.09), 3000, 9000) * np.exp(-t * 90) * 0.5) * attack(t, 5000)


# ---------------------------------------------------------------- instruments

def pluck(midi, length=0.9, bright=1.0):
    """Every harmonic fades faster than the one below it: a filter that closes."""
    t = seconds(length)
    f = hertz(midi)
    out = np.zeros_like(t)
    for n in range(1, 15):
        if f * n > 15000:
            break
        out += np.sin(2 * np.pi * f * n * t * (1 + 0.00008 * n * n) + n) / n * np.exp(-t * (4.2 + (n - 1) * 4.2 / bright))
    return out * attack(t, 900)


def saws(midi, length, cutoff, detune=0.0065, voices=5):
    """A wide stack of slightly detuned saws."""
    t = seconds(length)
    out = np.zeros((len(t), 2), dtype=np.float32)
    for v in range(voices):
        spread = (v / (voices - 1) - 0.5) * 2 if voices > 1 else 0
        f = hertz(midi) * (1 + spread * detune)
        phase = (f * t + rng.random()) % 1.0
        # Rounded corners, so that no harmonic folds back.
        d = f / RATE
        saw = 2 * phase - 1
        a = np.where(phase < d, phase / d, 0)
        b = np.where(phase > 1 - d, (phase - 1) / d, 0)
        saw -= np.where(phase < d, a + a - a * a - 1, 0) + np.where(phase > 1 - d, b * b + b + b + 1, 0)
        out[:, 0] += saw * np.sqrt((1 - spread * 0.85) / 2)
        out[:, 1] += saw * np.sqrt((1 + spread * 0.85) / 2)
    return band(out / voices, 60, cutoff)


def bass(midi, length):
    t = seconds(length)
    f = hertz(midi)
    out = np.sin(2 * np.pi * f * t) * 1.1
    for n in range(2, 12):
        out += np.sin(2 * np.pi * f * n * t) / n * np.exp(-t * (3 + n * 1.6)) * 0.9
    release = np.clip((length - t) / 0.03, 0, 1)
    return np.tanh(out * 1.3) * attack(t, 400) * release


def voice(midi, length, vowel):
    """A short sung syllable, from three resonances of a buzz."""
    t = seconds(length)
    f = hertz(midi) * (1 + 0.004 * np.sin(2 * np.pi * 5.5 * t))
    phase = 2 * np.pi * np.cumsum(f) / RATE
    formants = {"a": (800, 1150, 2900), "o": (450, 800, 2830), "e": (400, 1700, 2600)}[vowel]
    out = np.zeros_like(t)
    for n in range(1, 26):
        h = hertz(midi) * n
        weight = sum(g / (1 + ((h - c) / w) ** 2) for c, g, w in zip(formants, (1, 0.6, 0.25), (110, 130, 190)))
        out += np.sin(phase * n) * weight / n ** 0.4
    return out * attack(t, 160) * np.clip((length - t) / 0.05, 0, 1) * np.exp(-t * 2.2)


# ---------------------------------------------------------------- effects

def riser(length):
    t = seconds(length)
    u = t / length
    out = np.zeros((len(t), 2), dtype=np.float32)
    for side in range(2):
        for low, high, start in ((400, 1500, 0.0), (1500, 5000, 0.3), (5000, 14000, 0.55)):
            out[:, side] += band(noise(length), low, high) * np.clip((u - start) / (1 - start), 0, 1) ** 2.2
    tone = np.sin(2 * np.pi * np.cumsum(180 * 2 ** (u * 3.0)) / RATE) * u ** 3 * 0.5
    return out + tone[:, None]


def whoosh(length=0.5):
    t = seconds(length)
    u = t / length
    shape = np.sin(np.pi * np.minimum(u / 0.7, 1) / 2) ** 3 * np.where(u > 0.7, np.exp(-(u - 0.7) * 14), 1)
    left, right = band(noise(length), 500, 6000), band(noise(length), 500, 6000)
    pan = u
    return np.stack([left * np.sqrt(1 - pan * 0.8), right * np.sqrt(0.2 + pan * 0.8)], 1) * shape[:, None]


def impact(length=3.5):
    t = seconds(length)
    low = np.sin(2 * np.pi * (38 * t + 55 * 0.09 * (1 - np.exp(-t / 0.09)))) * np.exp(-t * 1.6)
    wash = np.stack([band(noise(length), 120, 5000) for _ in range(2)], 1) * (np.exp(-t * 3.2) * 0.30)[:, None]
    return np.tanh(low * 1.6)[:, None] * 0.9 + wash


def tick():
    t = seconds(0.05)
    return np.sin(2 * np.pi * 2600 * t) * np.exp(-t * 190) * attack(t, 6000)


def click():
    """The button of a mouse."""
    t = seconds(0.03)
    return band(noise(0.03), 1500, 9000) * np.exp(-t * 260) * attack(t, 9000)


def pop(midi):
    t = seconds(0.12)
    return np.sin(2 * np.pi * np.cumsum(hertz(midi) * (1 + 0.5 * np.exp(-t * 90))) / RATE) * np.exp(-t * 42) * attack(t, 3000)


# ---------------------------------------------------------------- the piece

# F sharp minor, then its major: open chords with a ninth, two bars each.
CHORDS = [(54, 57, 61, 64, 68), (50, 57, 61, 64, 66), (57, 61, 64, 68, 71), (52, 59, 64, 66, 68)]
ROOTS = [30, 26, 33, 28]


# Pieces that furnish the home of the film, as film.js counts them.
PIECES = 83


def silent(at):
    return any(a <= at < b - 1e-6 for a, b in SILENCES)


def drums():
    k, c, h, o, s = kick(), clap(), hat(), hat(True), snap()
    for step in range(int(LENGTH / (BEAT / 4))):
        at = step * BEAT / 4
        beat, part = divmod(step, 4)
        if silent(at) or at < DROP - 4 or at >= END + 0.01:
            continue
        full = DROP <= at < IMPORT or MOODS <= at < WALK or GRID <= at
        light = IMPORT <= at < MOODS or EDIT <= at < GRID
        airy = WALK <= at < EDIT
        if at < DROP:
            continue
        if part == 0 and (full or light):
            place("drums", at, k, 0.80 if full else 0.68)
        if airy and part == 0 and beat % 4 == 0 and at >= WALK + 4:
            place("drums", at, k, 0.55)
        if part == 0 and beat % 2 == 1 and (full or light):
            place("drums", at, c, 0.25 if full else 0.15)
        if airy and part == 0 and beat % 4 == 2 and at >= WALK + 4:
            place("drums", at, c, 0.12)
        if part == 2 and full:
            place("drums", at, o, 0.13, 0.15)
        if full or light or (airy and at >= WALK + 8):
            loud = (0.050, 0.022, 0.036, 0.028)[part] * (1.0 if full else 0.8)
            place("drums", at + (0.008 if part % 2 else 0), h, loud, 0.35 if step % 2 else -0.3)
        if light and step % 16 in (3, 6, 11, 14):
            place("drums", at, s, 0.085, -0.4 if step % 16 < 8 else 0.4)
    # Fills lead into the parts that open up.
    for end in (IMPORT, MOODS - 0.5, GRID - 0.25):
        for i in range(8):
            place("drums", end - (8 - i) * BEAT / 4, c, 0.05 + 0.022 * i)


def chord_at(at):
    index = int((at - DROP) // (2 * BAR)) % 4 if at >= DROP else int(at // (2 * BAR)) % 2
    return CHORDS[index], ROOTS[index]


def music():
    # Opening: single notes, like lines being drawn, and a low held tone.
    drone = saws(30, 12.0, 260) + saws(42, 12.0, 420) * 0.5
    t = seconds(12.0)
    place("music", 0, drone * (np.clip(t / 5, 0, 1) * np.clip((11.5 - t) / 0.05, 0, 1))[:, None], 0.34)
    line = [66, 73, 68, 69, 76, 73, 80, 78]
    for i in range(44):
        at = i * BEAT / 2 + 0.25
        if at >= 11.25:
            break
        note = pluck(line[(i * 3) % 8] + (12 if i % 5 == 4 else 0), 1.1, 0.45 + at / 10)
        place("music", at, note, 0.030 + 0.007 * at, 0.55 * np.sin(i * 1.7))
    # Chords: long under everything, stabs where it dances.
    for bar in range(int(DROP / BAR), int((END + 4) / BAR), 2):
        at = bar * BAR
        chord, _ = chord_at(at)
        airy, full = WALK <= at < EDIT, DROP <= at < IMPORT or MOODS <= at < WALK or at >= GRID
        length = min(2 * BAR, 2 * BAR)
        for midi in chord:
            pad = saws(midi + (12 if airy else 0), length + 0.6, 1500 if airy else 2600 if full else 1100)
            t = seconds(length + 0.6)
            shape = np.clip(t / (0.8 if airy else 0.03), 0, 1) * np.clip((length + 0.6 - t) / 0.6, 0, 1)
            place("music", at, pad * shape[:, None], 0.15 if full else 0.13 if airy else 0.10)
        if full:
            for half in range(4):
                for offset in (0, 0.75, 1.5):
                    start = at + (half * 2 + offset) * BEAT
                    if silent(start) or start >= END:
                        continue
                    for midi in chord[1:]:
                        stab = saws(midi + 12, 0.30, 5200, voices=3)
                        t = seconds(0.30)
                        place("music", start, stab * (np.exp(-t * 13) * attack(t, 2000))[:, None], 0.15)
    # The arpeggio runs from the drop to the end, higher and brighter in the open parts.
    order = [0, 2, 4, 1, 3, 4, 2, 3]
    for step in range(int((END - DROP) / (BEAT / 4))):
        at = DROP + step * BEAT / 4
        if silent(at) or step % 8 in (3, 6) and at < MOODS:
            continue
        chord, _ = chord_at(at)
        light = IMPORT <= at < MOODS or EDIT <= at < GRID
        midi = chord[order[step % 8]] + 12 + (12 if step % 16 >= 12 else 0)
        rise = np.clip((at - FURNISH) / (MOODS - FURNISH), 0, 1) if light and at < MOODS else 0.5
        note = pluck(midi, 0.55, 0.7 + rise)
        loud = 0.085 if light else 0.060
        side = 0.6 if step % 2 else -0.6
        place("music", at, note, loud, side * 0.6)
        place("music", at + BEAT * 0.75, note, loud * 0.34, -side)
        place("music", at + BEAT * 1.5, note, loud * 0.15, side)
    # Sung chops answer the drums in the open parts.
    chops = [(0.0, 73, "a"), (0.75, 76, "e"), (1.5, 73, "o"), (2.5, 68, "a"), (3.25, 69, "e"), (4.75, 73, "a"), (5.5, 76, "o"), (6.5, 80, "a")]
    for first, last in ((DROP + 8, IMPORT), (MOODS, WALK), (GRID, END)):
        for start in np.arange(first, last, 2 * BAR):
            for offset, midi, vowel in chops:
                at = start + offset * BEAT
                if at >= last or silent(at):
                    continue
                cut = voice(midi, 0.30, vowel)
                place("music", at, cut, 0.085, -0.2)
                place("music", at + BEAT * 0.75, cut, 0.035, 0.6)
    # A slow melody over the walk.
    tune = [(0, 80, 3), (3, 76, 1), (4, 78, 3), (7, 73, 1), (8, 76, 4), (12, 73, 2), (14, 71, 2), (16, 73, 6), (24, 80, 3), (27, 81, 1), (28, 85, 4)]
    for beat, midi, length in tune:
        at = WALK + beat * BEAT
        tone = saws(midi, length * BEAT + 0.8, 3000, 0.004, 3)
        t = seconds(length * BEAT + 0.8)
        shape = np.clip(t / 0.06, 0, 1) * np.clip((length * BEAT + 0.8 - t) / 0.8, 0, 1)
        place("music", at, tone * shape[:, None], 0.17)
    # Last chord, left to ring.
    for midi in (42, 54, 61, 66, 69, 73, 80):
        t = seconds(8.5)
        place("music", END, saws(midi, 8.5, 3200) * (np.exp(-t * 0.55) * attack(t, 200))[:, None], 0.19)
    for i, midi in enumerate((85, 80, 78, 73)):
        place("music", END + 0.5 + i * BEAT * 1.5, pluck(midi, 2.4, 1.0), 0.11, (-0.4, 0.4)[i % 2])


def low():
    groove = [(0, 0.45), (0.75, 0.2), (1.5, 0.45), (2.5, 0.2), (3.0, 0.2), (3.5, 0.45)]
    for bar in range(int(DROP / BAR), int(END / BAR)):
        at = bar * BAR
        _, root = chord_at(at)
        if WALK <= at < EDIT:
            if at >= WALK + 4:
                place("bass", at, bass(root + 12, BAR * 0.95), 0.16)
            continue
        full = at < IMPORT or MOODS <= at < WALK or at >= GRID
        for beat, length in groove:
            start = at + beat * BEAT
            if not silent(start):
                place("bass", start, bass(root + 12 + (12 if beat == 3.0 else 0), length), 0.36 if full else 0.28)


def effects():
    place("fx", OPEN + 5.5, riser(6.0), 0.105)
    place("fx", MOODS - 6.5, riser(6.0), 0.095)
    place("fx", GRID - 4.25, riser(4.0), 0.095)
    place("fx", ROOMS - 1.0, riser(1.0), 0.05)
    for at, gain in ((DROP, 0.62), (ROOMS, 0.28), (MOODS, 0.55), (WALK, 0.34), (GRID, 0.50), (END, 0.66)):
        place("fx", at, impact(), gain)
    for cut in CUTS:
        if cut not in (DROP, MOODS, GRID):
            place("fx", cut - 0.36, whoosh(), 0.10)
    # What the interface does: the plan is read, each piece of furniture lands, someone clicks.
    place("fx", 36.6, riser(1.4), 0.05)
    place("fx", 38.0, impact(), 0.30)
    for i in range(PIECES):
        note = (66, 69, 73, 76, 78, 81)[(i * 5) % 6]
        place("fx", 51 + 8 * (1 - (1 - i / PIECES) ** 1.35), pop(note), 0.075, 0.8 * np.sin(i * 2.4))
    for at in (94.5, 97.0, 97.55, 100.5):
        place("fx", at, click(), 0.35, 0.1)
    for i in range(4):
        place("fx", 97.8 + i * BEAT, whoosh(0.3), 0.06)
    for i in range(23):
        place("fx", i * BEAT, tick(), 0.05 + 0.002 * i, 0.3 if i % 2 else -0.3)


def reverb(signal, length, wet):
    count = int(length * RATE)
    t = np.arange(count) / RATE
    size = 1 << int(np.ceil(np.log2(len(signal) + count)))
    out = np.zeros_like(signal)
    for side in range(2):
        room = rng.normal(0, 1, count) * np.exp(-t * 6.0 / length)
        room[: int(0.012 * RATE)] = 0
        room = band(room.astype(np.float32), 250, 7000)
        room /= np.sqrt(np.sum(room ** 2))
        out[:, side] = np.fft.irfft(np.fft.rfft(signal[:, side], size) * np.fft.rfft(room, size), size)[: len(signal)]
    return signal + out.astype(np.float32) * wet


def duck():
    """Everything breathes with the kick."""
    gain = np.ones(int(LENGTH * RATE), dtype=np.float32)
    t = seconds(BEAT)
    dip = 1 - 0.72 * np.exp(-t * 9.5) * np.clip(t / 0.004, 0, 1)
    for beat in range(int(LENGTH / BEAT)):
        at = beat * BEAT
        if at < DROP or WALK <= at < EDIT or at >= END or silent(at):
            continue
        begin = int(at * RATE)
        gain[begin:begin + len(dip)] = dip
    return gain[:, None]


def main(path):
    drums()
    music()
    low()
    effects()
    pump = duck()
    out = reverb(mix["drums"], 0.7, 0.10)
    out += reverb(band(mix["music"], 140, 17000), 2.4, 0.34) * pump
    out += np.repeat(band(mix["bass"], 32, 5000).mean(1, keepdims=True), 2, 1) * pump
    out += reverb(mix["fx"], 1.8, 0.25)
    for a, b in SILENCES:
        begin, end = int(a * RATE), int(b * RATE)
        fade = np.ones(end - begin) * 0.0
        ramp = int(0.05 * RATE)
        fade[:ramp] = np.linspace(1, 0, ramp)
        out[begin:end] *= np.maximum(fade, 0.10)[:, None]
    # Loud parts are pressed softly, then the peaks are held under full scale.
    out = np.tanh(out * 1.25)
    out /= np.max(np.abs(out)) / 0.89
    tail = int(1.5 * RATE)
    stop = int(120.0 * RATE)
    out = out[:stop]
    out[-tail:] *= (np.linspace(1, 0, tail) ** 1.5)[:, None]
    out[:480] *= np.linspace(0, 1, 480)[:, None]
    with wave.open(path, "wb") as file:
        file.setnchannels(2)
        file.setsampwidth(2)
        file.setframerate(RATE)
        file.writeframes((np.clip(out, -1, 1) * 32767).astype("<i2").tobytes())


if __name__ == "__main__":
    main(sys.argv[1])
