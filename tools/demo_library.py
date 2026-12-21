#!/usr/bin/env python3
"""Biblioteca inventada para las capturas: artistas, discos y carátulas que no existen.

    python tools/demo_library.py CARPETA

Deja en CARPETA `Music/` (canciones en silencio, con sus etiquetas y su carátula) y las estrellas y
playlists tal como las guarda Kachiri: en `android/` y en `pc/data/`. Necesita ffmpeg y Pillow.
"""
import math, os, random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageDraw, ImageFilter

OUT = sys.argv[1]
S = 640

ALBUMS = [
    ("Niebla Eléctrica", "Ciudad sin mapa", "tram", ["Farolas", "Ciudad sin mapa", "El último tranvía", "Ruido blanco", "Coordenadas", "Madrugada en bucle", "Luz de emergencia"]),
    ("Paper Lighthouse", "Small Hours", "moon", ["Harbour Lights", "Small Hours", "Letters to the Tide", "Slow Ferry", "Salt and Static"]),
    ("Nube 404", "Página no encontrada", "grid", ["404", "Caché", "Reinicio en frío", "Sin señal", "Bucle infinito"]),
    ("The Quiet Engines", "Northbound", "road", ["Northbound", "Cold Start", "Every Second Light", "Mile Marker 9", "Idle"]),
    ("Los Calcetines Perdidos", "Lavadora, vol. 1", "wash", ["El calcetín izquierdo", "Suavizante", "Tendedero blues", "A cuarenta grados", "Pinza rota"]),
    ("Marta Océano", "Mareas", "waves", ["Bajamar", "Mareas", "Sal en los bolsillos", "Faro", "Volver nadando"]),
    ("Kite Season", "Above the Rooftops", "kite", ["Above the Rooftops", "String Theory", "Tailwind", "Half a Mile of Sky"]),
    ("Sinfonía de Bolsillo", "Piezas mínimas", "circles", ["Preludio de ascensor", "Vals para un paraguas", "Nocturno con nevera", "Marcha breve"]),
]
STARS = {"El último tranvía": 5, "Farolas": 4, "Ruido blanco": 4, "Coordenadas": 3, "Madrugada en bucle": 5, "Luz de emergencia": 3, "Harbour Lights": 5, "Small Hours": 4,
         "Slow Ferry": 3, "404": 4, "Caché": 3, "Northbound": 5, "Cold Start": 4, "Every Second Light": 5, "Suavizante": 4, "Tendedero blues": 3, "Mareas": 5, "Bajamar": 4,
         "Faro": 3, "Above the Rooftops": 5, "Tailwind": 4, "Vals para un paraguas": 5, "Preludio de ascensor": 4}
PLAYLISTS = {
    "Deep work": ["Preludio de ascensor", "Slow Ferry", "Caché", "Nocturno con nevera", "Small Hours", "Bajamar"],
    "Road trip": ["Northbound", "Mile Marker 9", "El último tranvía", "Tailwind", "Every Second Light", "Farolas", "Volver nadando"],
    "Five stars": [t for t, n in STARS.items() if n == 5],
    "Sunday morning": ["Harbour Lights", "Mareas", "Vals para un paraguas", "Suavizante", "Half a Mile of Sky"],
}


def gradient(top, bottom):
    im = Image.new("RGB", (S, S))
    d = ImageDraw.Draw(im)
    for y in range(S):
        t = y / S
        d.line([(0, y), (S, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    return im


def cover(kind):
    r = random.Random(kind)
    if kind == "tram":
        im = gradient((30, 24, 54), (198, 92, 70)); glow = Image.new("RGB", (S, S)); d = ImageDraw.Draw(glow)
        for i in range(7):
            x = 60 + i * 88
            d.ellipse([x - 26, 150 - 26, x + 26, 150 + 26], fill=(255, 196, 110))
        im = Image.blend(im, Image.composite(glow.filter(ImageFilter.GaussianBlur(22)), im, glow.convert("L").filter(ImageFilter.GaussianBlur(26))), 0.75)
        d = ImageDraw.Draw(im)
        for i in range(7):
            x = 60 + i * 88
            d.line([(x, 150), (x, 470)], fill=(20, 16, 34), width=5); d.ellipse([x - 9, 141, x + 9, 159], fill=(255, 232, 190))
        d.rectangle([0, 470, S, S], fill=(18, 14, 30)); d.rounded_rectangle([150, 330, 500, 490], 26, fill=(236, 178, 74))
        for i in range(4): d.rounded_rectangle([176 + i * 80, 356, 236 + i * 80, 420], 8, fill=(52, 38, 66))
        for x in (225, 425): d.ellipse([x - 24, 470, x + 24, 518], fill=(8, 6, 14))
        for y in (522, 540): d.line([(0, y), (S, y)], fill=(120, 96, 110), width=3)
    elif kind == "moon":
        im = gradient((12, 26, 48), (44, 92, 120)); d = ImageDraw.Draw(im)
        d.ellipse([370, 90, 530, 250], fill=(244, 236, 208))
        for i in range(16):
            w = 120 + r.random() * 160 - i * 4; y = 400 + i * 14
            d.line([(450 - w / 2, y), (450 + w / 2, y)], fill=(210, 214, 200), width=4)
        d.polygon([(120, 400), (176, 400), (164, 190), (132, 190)], fill=(238, 238, 232)); d.rectangle([126, 158, 170, 190], fill=(230, 90, 70)); d.polygon([(118, 158), (178, 158), (148, 124)], fill=(60, 30, 44))
        d.polygon([(170, 166), (170, 182), (352, 226), (352, 134)], fill=(96, 128, 138)); d.rectangle([60, 396, 240, 412], fill=(14, 20, 34))
    elif kind == "grid":
        im = Image.new("RGB", (S, S), (240, 238, 232)); d = ImageDraw.Draw(im); c = [(28, 28, 34), (238, 82, 60), (52, 110, 220), (246, 190, 50)]
        for y in range(8):
            for x in range(8):
                if r.random() < 0.72: d.rectangle([x * 80 + 6, y * 80 + 6, x * 80 + 74, y * 80 + 74], fill=c[min(3, int(r.random() ** 2.2 * 4))])
        d.rectangle([326, 246, 554, 394], fill=(240, 238, 232))
    elif kind == "road":
        im = gradient((236, 142, 86), (250, 214, 156)); d = ImageDraw.Draw(im)
        d.ellipse([240, 190, 400, 350], fill=(255, 244, 220)); d.polygon([(0, 360), (170, 220), (330, 360)], fill=(120, 72, 92)); d.polygon([(250, 360), (470, 190), (S, 330), (S, 360)], fill=(92, 56, 82))
        d.rectangle([0, 356, S, S], fill=(52, 36, 58)); d.polygon([(300, 356), (340, 356), (560, S), (80, S)], fill=(30, 24, 36))
        for i in range(6):
            y = 370 + i * i * 9; h = 6 + i * 7; w = 2 + i * 2; d.rectangle([320 - w, y, 320 + w, y + h], fill=(250, 214, 156))
    elif kind == "wash":
        im = Image.new("RGB", (S, S), (122, 196, 196)); d = ImageDraw.Draw(im)
        d.rounded_rectangle([110, 80, 530, 560], 34, fill=(248, 248, 244)); d.line([(110, 180), (530, 180)], fill=(200, 208, 206), width=5)
        d.ellipse([440, 108, 486, 154], fill=(240, 110, 90)); d.rounded_rectangle([146, 112, 300, 150], 10, fill=(206, 216, 214))
        d.ellipse([180, 220, 460, 500], fill=(70, 86, 104)); d.ellipse([210, 250, 430, 470], fill=(112, 164, 206))
        d.pieslice([210, 250, 430, 470], 10, 170, fill=(222, 238, 246)); d.rounded_rectangle([286, 290, 330, 390], 16, fill=(240, 110, 90)); d.rounded_rectangle([286, 356, 380, 398], 18, fill=(240, 110, 90))
        for y in (306, 326): d.rectangle([286, y, 330, y + 9], fill=(250, 240, 230))
    elif kind == "waves":
        im = gradient((250, 226, 200), (240, 170, 150)); d = ImageDraw.Draw(im); d.ellipse([90, 110, 230, 250], fill=(232, 96, 82))
        for i, c in enumerate([(90, 176, 186), (54, 138, 160), (32, 100, 132), (20, 68, 100), (12, 42, 70)]):
            b = 300 + i * 66; d.polygon([(0, S)] + [(x, b + 24 * math.sin(x / 62 + i * 1.7) + 8 * math.sin(x / 21 + i)) for x in range(0, S + 8, 8)] + [(S, S)], fill=c)
    elif kind == "kite":
        im = gradient((70, 150, 226), (190, 226, 246)); d = ImageDraw.Draw(im)
        for x, y, k in ((110, 170, 1), (430, 300, 1.3), (250, 420, .8)):
            for dx, dy, q in ((0, 0, 40), (44, -16, 50), (92, 0, 38)): d.ellipse([x + (dx - q) * k, y + (dy - q * .7) * k, x + (dx + q) * k, y + (dy + q * .7) * k], fill=(246, 250, 252))
        d.line([(430, 210), (380, 330), (420, 430), (330, 560)], fill=(60, 60, 80), width=3, joint="curve"); d.polygon([(430, 60), (510, 130), (430, 240), (350, 130)], fill=(240, 90, 70)); d.polygon([(430, 60), (510, 130), (430, 130)], fill=(250, 196, 66)); d.polygon([(350, 130), (430, 130), (430, 240)], fill=(250, 196, 66))
        for i in range(9): h = 40 + r.random() * 70; d.rectangle([i * 74, S - h, i * 74 + 74, S], fill=(54, 62, 90)); d.polygon([(i * 74 - 4, S - h), (i * 74 + 78, S - h), (i * 74 + 37, S - h - 34)], fill=(150, 74, 70))
    else:
        im = Image.new("RGB", (S, S), (32, 34, 40)); d = ImageDraw.Draw(im)
        for i, c in enumerate([(240, 164, 74), (232, 226, 210), (196, 92, 78), (96, 140, 146), (240, 164, 74), (232, 226, 210)]):
            q = 270 - i * 44; x = 320 + 26 * math.cos(i * 1.3); y = 320 + 26 * math.sin(i * 1.3); d.ellipse([x - q, y - q, x + q, y + q], outline=c, width=15)
    return im


os.makedirs(f"{OUT}/covers", exist_ok=True)
jobs, where, rnd = [], {}, random.Random(4)
for artist, album, kind, songs in ALBUMS:
    cover(kind).save(f"{OUT}/covers/{kind}.jpg", quality=92)
    os.makedirs(f"{OUT}/Music/{artist}/{album}", exist_ok=True)
    for i, title in enumerate(songs, 1):
        rel = f"{artist}/{album}/{i:02} {title}.mp3"
        secs = rnd.randint(150, 290)
        where[title] = (rel, secs, artist)
        jobs.append(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-t", str(secs), "-i", "anullsrc=r=44100:cl=mono", "-i", f"{OUT}/covers/{kind}.jpg", "-map", "0", "-map", "1", "-b:a", "32k", "-c:v", "copy",
                     "-disposition:v", "attached_pic", "-id3v2_version", "3", "-metadata", f"title={title}", "-metadata", f"artist={artist}", "-metadata", f"album={album}", "-metadata", f"track={i}", f"{OUT}/Music/{rel}"])
with ThreadPoolExecutor(3) as ex:
    for p in ex.map(lambda j: subprocess.run(j).returncode, jobs):
        assert p == 0


def data(folder, prefix, sep):
    """Estrellas y playlists como las guarda Kachiri; `prefix` es dónde queda la música."""
    path = lambda t: prefix + where[t][0].replace("/", sep)
    os.makedirs(f"{folder}/playlists", exist_ok=True)
    with open(f"{folder}/ratings.tsv", "w", encoding="utf-8", newline="\n") as f:
        f.write("# Kachiri ratings 2: stars, changed (unix ms), duration (s), artist, title, file\n")
        for t, n in STARS.items():
            f.write(f"{n}\t0\t{where[t][1]}.0\t{where[t][2]}\t{t}\t{path(t)}\n")
    for name, titles in PLAYLISTS.items():
        with open(f"{folder}/playlists/{name}.m3u8", "w", encoding="utf-8", newline="\n") as f:
            f.write("#EXTM3U\n#KACHIRI:1\n")
            for t in titles:
                rel, secs, artist = where[t]
                f.write(f"#EXTALB:{rel.split('/')[1]}\n#KACHIRI-TITLE:{t}\n#KACHIRI-ARTIST:{artist}\n#EXTINF:{secs},{artist} - {t}\n{path(t)}\n")


data(f"{OUT}/android", "Music/Kachiri/", "/")  # va en Android/media/com.dusthandler.kachiri/
music = os.path.abspath(f"{OUT}/Music")
data(f"{OUT}/pc/data", music + os.sep, os.sep)  # va junto a kachiri.exe
with open(f"{OUT}/pc/data/settings.cfg", "w", encoding="utf-8", newline="\n") as f:
    f.write(f"volume=0.8\nwidth=1280\nheight=720\nlang=en\nlib_sort=artist\nlibrary={music}\n")
print(len(jobs), "canciones")
