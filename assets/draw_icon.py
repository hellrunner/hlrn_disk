"""Draws the app icon from scratch: python draw_icon.py [preview.png]"""
import sys
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw

S = 1536                      # drawn large, shrunk later
BLACK, RED, DEEP, WHITE = (9, 9, 9), (178, 28, 32), (96, 18, 20), (214, 205, 195)
U = S / 100                   # all coordinates are 0..100

def layer():
    return Image.new("L", (S, S))

def blade(d, a, b, w, fat=0.45, rag=0.10, seed=0, n=26, bend=0.0):
    """A stroke sharp at both ends, with torn edges. fat: where it is widest."""
    rng = np.random.default_rng(seed)
    a, b = np.array(a, float), np.array(b, float)
    v = b - a; L = np.hypot(*v); t = v / L; m = np.array([-t[1], t[0]])
    left, right = [], []
    for s in np.linspace(0, 1, n):
        k = (s / fat) ** 0.55 if s < fat else ((1 - s) / (1 - fat)) ** 0.55
        c = a + v * s + m * bend * L * np.sin(np.pi * s)
        j = rng.normal(0, rag, 2) * w * (0 < s < 1)
        left.append(tuple((c + m * (w / 2 * k + j[0])) * U)); right.append(tuple((c - m * (w / 2 * k + j[1])) * U))
    d.polygon(left + right[::-1], fill=255)

def thorns(d, a, b, size, seed, count):
    """Little spikes growing off a stroke."""
    rng = np.random.default_rng(seed)
    a, b = np.array(a, float), np.array(b, float)
    t = (b - a) / np.hypot(*(b - a)); m = np.array([-t[1], t[0]])
    for i in range(count):
        p = a + (b - a) * rng.uniform(0.18, 0.82)
        side = 1 if i % 2 else -1
        q = p + m * side * size * rng.uniform(0.7, 1.3) + t * size * rng.uniform(-0.9, 0.9)
        blade(d, p - m * side * 2, q, 2.6, 0.25, 0.05, seed + i)

def ring(d, r, w, start, end, seed, cx=50, cy=50):
    """Brush ring: thickness breathes, ends are sharp. Angles in degrees, 0 = top, clockwise."""
    rng = np.random.default_rng(seed)
    n = 220; out, inn = [], []
    wob = np.convolve(rng.normal(0, 1, n + 20), np.ones(7) / 7, "same")[10:n + 10]
    for i, s in enumerate(np.linspace(0, 1, n)):
        an = np.radians(start + (end - start) * s)
        k = min(1, (s / 0.10) ** 0.7, ((1 - s) / 0.22) ** 0.7) if 0 < s < 1 else 0
        k *= 0.82 + 0.25 * np.sin(s * 5 + 1)
        c = np.array([np.sin(an), -np.cos(an)])
        o = r + w / 2 * k + wob[i] * 0.55 * k; q = r - w / 2 * k + wob[-i] * 0.55 * k
        out.append(((cx + c[0] * o) * U, (cy + c[1] * o) * U)); inn.append(((cx + c[0] * q) * U, (cy + c[1] * q) * U))
    d.polygon(out + inn[::-1], fill=255)

def glitch(mask, seed, count, shift):
    a, rng = np.asarray(mask).copy(), np.random.default_rng(seed)
    for _ in range(count):
        y, h = int(rng.uniform(0.2, 0.8) * S), int(rng.uniform(0.006, 0.022) * S)
        a[y:y + h] = np.roll(a[y:y + h], int(rng.choice([-1, 1]) * rng.uniform(0.4, 1) * shift * U), axis=1)
    return Image.fromarray(a)

def tile():
    im = Image.new("RGBA", (S, S)); d = ImageDraw.Draw(im)
    d.rounded_rectangle((0, 0, S - 1, S - 1), int(S * 0.17), fill=BLACK + (255,))
    return im

def disk(d, k=1.0, detail=True, fat=9):
    """A drive made of blades: a torn box, a head arm over it and a status slash."""
    p = lambda x, y: (50 + (x - 50) * k, 50 + (y - 50) * k)
    rag = 0.07 if detail else 0.02
    lines = [((14, 24), (86, 24), fat), ((14, 76), (86, 76), fat), ((20, 14), (20, 86), fat), ((80, 14), (80, 86), fat),
             ((36, 67), (66, 33), fat * 1.25)]
    for i, (a, b, w) in enumerate(lines):
        blade(d, p(*a), p(*b), w * k, 0.5, rag, i + 1)
    if detail:
        thorns(d, p(38, 66), p(64, 36), 7 * k, 40, 4)

def icon(small=False):
    im = tile()
    red, white = layer(), layer()
    ring(ImageDraw.Draw(red), 38, 13 if small else 9, 28, 338, 4)
    disk(ImageDraw.Draw(white), 0.60 if small else 0.56, not small, 17 if small else 11)
    if not small:
        white, red = glitch(white, 3, 5, 2.5), glitch(red, 5, 6, 3)
    im.paste(RED, (0, 0), red); im.paste(WHITE, (0, 0), white)
    a = Image.new("L", (S, S)); ImageDraw.Draw(a).rounded_rectangle((0, 0, S - 1, S - 1), int(S * 0.17), fill=255); im.putalpha(a)
    return im

if __name__ == "__main__":
    here = Path(__file__).parent
    big, small = icon(), icon(True)
    sizes = {n: (small if n <= 40 else big).resize((n, n), Image.LANCZOS) for n in (256, 128, 64, 48, 40, 32, 24, 20, 16)}
    sizes[256].save(here / "icon.ico", append_images=[v for k, v in sizes.items() if k != 256], sizes=[(k, k) for k in sizes])
    (here / "icon.rgba").write_bytes(sizes[64].tobytes())
    sizes[256].save(here.parent / "docs" / "icon.png")
    if len(sys.argv) > 1:
        p = Image.new("RGB", (420, 270), (46, 46, 52)); p.paste(sizes[256], (6, 6), sizes[256]); y = 6
        for z in (64, 48, 32, 24, 16):
            p.paste(sizes[z], (290, y), sizes[z]); y += z + 8
        p.save(sys.argv[1])
