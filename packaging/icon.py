#!/usr/bin/env python3
"""El icono de Kachiri: tres barras de ecualizador, centradas, las mismas que en la app de Android.

Sin nada más, vuelve a crear assets/kachiri.png y assets/kachiri.ico. Hace falta Pillow.
"""
import pathlib

from PIL import Image, ImageDraw

BACK, BARS = (0x1D, 0x1D, 0x1D, 255), (0xF2, 0xA5, 0x4A, 255)
# Cada barra, en un cuadro de 256: dónde empieza y dónde acaba por arriba. Miden 32 de ancho y acaban en 188.
SHAPES = ((64, 116), (112, 68), (160, 96))


def draw(size, plate=True):
    """El icono a ese tamaño. Sin `plate`, solo las barras, sobre nada."""
    k = 8 if size < 200 else 4  # se dibuja más grande y se reduce, para que los bordes salgan suaves
    s = size * k / 256
    im = Image.new("RGBA", (size * k, size * k))
    d = ImageDraw.Draw(im)
    if plate:
        d.rounded_rectangle([5 * s, 5 * s, 251 * s - 1, 251 * s - 1], 56 * s, fill=BACK)
    for x, top in SHAPES:
        d.rounded_rectangle([x * s, top * s, (x + 32) * s - 1, 188 * s - 1], 16 * s, fill=BARS)
    return im.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    assets = pathlib.Path(__file__).resolve().parents[1] / "assets"
    big = draw(256)
    big.save(assets / "kachiri.png", optimize=True)
    sizes = (16, 24, 32, 48, 64, 128)
    big.save(assets / "kachiri.ico", sizes=[(n, n) for n in (*sizes, 256)], append_images=[draw(n) for n in sizes])
