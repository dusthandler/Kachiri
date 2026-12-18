#!/usr/bin/env python3
"""Genera THIRD-PARTY-LICENSES.txt: las bibliotecas que van dentro de Kachiri y sus licencias.

Uso: python3 packaging/third_party.py > THIRD-PARTY-LICENSES.txt
Lee las dependencias reales de cada sistema con `cargo tree` y copia los textos de licencia que
trae cada una en su código fuente.
"""
import hashlib, json, os, re, subprocess, sys

TARGETS = ["x86_64-pc-windows-gnu", "x86_64-unknown-linux-gnu"]
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
os.chdir(ROOT)

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1"], text=True))
by_id = {(p["name"], p["version"]): p for p in meta["packages"]}
me = meta["resolve"]["root"]
root_name = next(p["name"] for p in meta["packages"] if p["id"] == me)

used = set()
for t in TARGETS:
    out = subprocess.check_output(
        ["cargo", "tree", "-e", "normal", "--target", t, "--prefix", "none", "--format", "{p}"], text=True
    )
    for line in out.splitlines():
        m = re.match(r"(\S+) v(\S+)", line)
        if m and m.group(1) != root_name:
            used.add((m.group(1), m.group(2)))

texts = {}  # hash -> texto
rows = []
for name, ver in sorted(used, key=lambda x: (x[0].lower(), x[1])):
    p = by_id[(name, ver)]
    d = os.path.dirname(p["manifest_path"])
    refs = []
    for f in sorted(os.listdir(d)):
        if "gpl" in f.lower() and " OR " in (p.get("license") or ""):
            continue  # se usa bajo la otra licencia que ofrece
        if re.match(r"(?i)(licen[sc]e|copying|notice|unlicense|copyright)", f) and os.path.isfile(os.path.join(d, f)):
            txt = open(os.path.join(d, f), encoding="utf-8", errors="replace").read().strip()
            txt = "\n".join(l.rstrip() for l in txt.replace("\r\n", "\n").split("\n"))
            h = hashlib.sha1(txt.encode()).hexdigest()[:8]
            texts.setdefault(h, txt)
            if h not in refs:
                refs.append(h)
    who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p.get("authors") or [])
    rows.append((name, ver, p.get("license") or "?", p.get("repository") or "", refs, who))

w = sys.stdout.write
w("""KACHIRI - THIRD-PARTY LICENSES / LICENCIAS DE TERCEROS
============================================================

Kachiri itself is MIT-licensed (see LICENSE.txt). It includes the open-source software listed
here, each part under its own license.
Kachiri tiene licencia MIT (ver LICENSE.txt). Incluye el software libre de esta lista; cada
parte conserva su licencia.

First the list of components (license and where the source lives); then each license or notice
text once, with a reference [xxxxxxxx].
Primero va la lista de componentes (con su licencia y dónde está su código); después, una sola
vez, el texto de cada licencia o aviso, con una referencia [xxxxxxxx].

Notes / Notas:
- Symphonia (audio decoding) is MPL-2.0. Kachiri uses it unmodified; its source code is at
  https://github.com/pdeljanov/Symphonia and the license text at https://mozilla.org/MPL/2.0/
  Symphonia (decodificación de audio) tiene licencia MPL-2.0. Kachiri la usa sin modificar; su
  código está en esa dirección.
- egui/eframe (user interface): MIT or Apache-2.0, Copyright (c) 2018-2021 Emil Ernerfeldt.
  The fonts bundled with it keep their own licenses: Ubuntu Light (Ubuntu Font Licence 1.0),
  Hack (MIT), Noto Emoji (OFL 1.1), emoji-icon-font (MIT).
  Las tipografías que trae conservan sus licencias.
- libopus (Opus decoding): 3-clause BSD, Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
  Jean-Marc Valin, Timothy B. Terriberry, CSIRO, Gregory Maxwell, Mark Borgerding, Erik de
  Castro Lopo, Mozilla, Amazon.
- Where a component offers a choice of licenses, Kachiri uses it under the MIT or Apache-2.0
  option. / Donde un componente deja elegir licencia, se usa bajo MIT o Apache-2.0.

COMPONENTS / COMPONENTES
------------------------------------------------------------
""")
for name, ver, lic, repo, refs, who in rows:
    tail = " ".join("[" + r + "]" for r in refs) if refs else (f"© {who}" if who else "")
    w(f"{name} {ver} — {lic} — {repo}  {tail}".rstrip() + "\n")
w("\nLICENSE TEXTS / TEXTOS DE LAS LICENCIAS\n" + "-" * 60 + "\n")
for h, txt in texts.items():
    w(f"\n[{h}]\n{'-' * 10}\n{txt}\n")
