#!/usr/bin/env python3
"""Prepara la carpeta del paquete para la Microsoft Store: dist/store/Kachiri.

El paquete se cierra después en Windows con pack.ps1, que usa las herramientas del Windows SDK.

    CARGO_TARGET_DIR=target-store cargo build --release --no-default-features --target x86_64-pc-windows-gnu
    python3 packaging/windows/store/prepare.py

Hace falta Pillow.
"""
import pathlib
import re
import shutil
import subprocess
import sys

from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[2]
OUT = ROOT / "dist/store/Kachiri"
sys.path.insert(0, str(ROOT / "packaging"))
from icon import draw  # noqa: E402

EXE = ROOT / "target-store/x86_64-pc-windows-gnu/release/kachiri.exe"
TEXTS = {
    "en-US": {"Description": "Light, fast music player for your own files"},
    "es-ES": {"Description": "Reproductor de música ligero y rápido para tus archivos"},
}

def tile(w, h, mark):
    """Un cuadro del menú Inicio: solo las barras, sobre el color de fondo que pone el manifiesto."""
    im = Image.new("RGBA", (w, h))
    m = draw(mark, plate=False)
    im.alpha_composite(m, ((w - mark) // 2, (h - mark) // 2))
    return im


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    assets = OUT / "Assets"
    assets.mkdir(parents=True)
    shutil.copy(EXE, OUT / "kachiri.exe")
    shutil.copy(ROOT / "LICENSE", OUT / "LICENSE.txt")
    (OUT / "THIRD-PARTY-LICENSES.txt").write_bytes(
        subprocess.run(["python3", str(ROOT / "packaging/third_party.py")], cwd=ROOT, check=True, capture_output=True).stdout
    )

    for scale in (100, 125, 150, 200, 400):
        px = lambda n: round(n * scale / 100)
        draw(px(44)).save(assets / f"Square44x44Logo.scale-{scale}.png")
        draw(px(50)).save(assets / f"StoreLogo.scale-{scale}.png")
        tile(px(71), px(71), px(60)).save(assets / f"Square71x71Logo.scale-{scale}.png")
        tile(px(150), px(150), px(110)).save(assets / f"Square150x150Logo.scale-{scale}.png")
        tile(px(310), px(150), px(110)).save(assets / f"Wide310x150Logo.scale-{scale}.png")
        tile(px(310), px(310), px(220)).save(assets / f"Square310x310Logo.scale-{scale}.png")
    for size in (16, 20, 24, 30, 32, 36, 40, 44, 48, 60, 64, 72, 80, 96, 256):
        for form in ("", "_altform-unplated", "_altform-lightunplated"):
            draw(size).save(assets / f"Square44x44Logo.targetsize-{size}{form}.png")

    for lang, texts in TEXTS.items():
        d = OUT / "Strings" / lang
        d.mkdir(parents=True)
        rows = "".join(f'  <data name="{k}" xml:space="preserve"><value>{v}</value></data>\n' for k, v in texts.items())
        head = "".join(
            f'  <resheader name="{k}"><value>{v}</value></resheader>\n'
            for k, v in (
                ("resmimetype", "text/microsoft-resx"),
                ("version", "2.0"),
                ("reader", "System.Resources.ResXResourceReader, System.Windows.Forms, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089"),
                ("writer", "System.Resources.ResXResourceWriter, System.Windows.Forms, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089"),
            )
        )
        (d / "Resources.resw").write_text(f'<?xml version="1.0" encoding="utf-8"?>\n<root>\n{head}{rows}</root>\n', encoding="utf-8")

    version = re.search(r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)
    table = [l.split("\t") for l in (ROOT / "packaging/formats.tsv").read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    types = "\n".join(f"              <uap:FileType>.{r[0]}</uap:FileType>" for r in table if r[2] == "yes")
    manifest = (HERE / "AppxManifest.xml").read_text(encoding="utf-8")
    manifest = re.sub(r"<!--.*?-->\s*", "", manifest, flags=re.S).replace("@VERSION@", version).replace("@FILETYPES@", types)
    (OUT / "AppxManifest.xml").write_text(manifest, encoding="utf-8")
    print(f"{OUT}: Kachiri {version}, {sum(1 for _ in OUT.rglob('*') if _.is_file())} archivos")


main()
