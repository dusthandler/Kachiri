#!/usr/bin/env bash
# Compila Kachiri y prepara todo lo que se publica, en dist/:
#   Windows: instalador (.exe) y versión portable (.zip)
#   Linux:   paquetes .deb y .rpm y versión portable (.tar.xz)
#
# Uso:  packaging/build.sh            compila y empaqueta
#       packaging/build.sh --no-build empaqueta lo ya compilado
#
# Hace falta: Rust con el destino x86_64-pc-windows-gnu (mingw-w64), cargo-zigbuild (para que el
# programa de Linux valga en distribuciones con glibc 2.31 o posterior), makensis (NSIS 3),
# dpkg-deb, rpmbuild, 7z (p7zip), xz y Python 3 con Pillow.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

NAME=$(sed -n 's/^pub const NAME: &str = "\(.*\)";/\1/p' src/app.rs)
ID=$(sed -n 's/^pub const ID: &str = "\(.*\)";/\1/p' src/app.rs)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
PUBLISHER=$(sed -n 's/^authors = \["\(.*\)"\]/\1/p' Cargo.toml)
MAINTAINER="$PUBLISHER <dusthandler@users.noreply.github.com>"
DESC_EN="Light, fast music player for your own files"
DESC_ES="Reproductor de música ligero y rápido para tus archivos"
WIN_EXE=target/x86_64-pc-windows-gnu/release/$ID.exe
LIN_BIN=${CARGO_ZIG_TARGET_DIR:-target-zig}/x86_64-unknown-linux-gnu/release/$ID
[ -n "$NAME" ] && [ -n "$ID" ] && [ -n "$VERSION" ] && [ -n "$PUBLISHER" ]

if [ "${1:-}" != "--no-build" ]; then
    cargo build --release --target x86_64-pc-windows-gnu
    CARGO_TARGET_DIR=${CARGO_ZIG_TARGET_DIR:-target-zig} cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31
fi

DIST=$ROOT/dist
STAGE=$DIST/.stage
rm -rf "$DIST"
mkdir -p "$STAGE/docs"

# ---------------------------------------------------------------- lo común
cp LICENSE "$STAGE/docs/LICENSE.txt"
cp packaging/docs/README.txt packaging/docs/LEEME.txt "$STAGE/docs/"
chmod 644 "$STAGE/docs/"*
python3 packaging/third_party.py > "$STAGE/docs/THIRD-PARTY-LICENSES.txt"

# Los tipos de archivo, de un solo sitio (formats.tsv), comprobados contra el programa.
python3 - "$NAME" "$STAGE" <<'PY'
import re, sys
name, stage = sys.argv[1:]
rows = [l.rstrip("\n").split("\t") for l in open("packaging/formats.tsv", encoding="utf-8") if l.strip() and not l.startswith("#")]
code = re.search(r"AUDIO_EXTS: &\[&str\] = &\[(.*?)\];", open("src/library.rs", encoding="utf-8").read(), re.S).group(1)
in_code = set(re.findall(r'"(\w+)"', code))
in_table = {r[0] for r in rows}
assert in_code == in_table, f"formats.tsv y AUDIO_EXTS no coinciden: {in_code ^ in_table}"
with open(f"{stage}/exts.nsh", "w", encoding="utf-8") as f:
    f.write("!macro ForEachExt M\n")
    for ext, desc, win, *_ in rows:
        if win == "yes":
            f.write(f'  !insertmacro ${{M}} "{ext}" "{desc}"\n')
    f.write("!macroend\n")
mimes = []
for r in rows:
    for m in (r[3] if len(r) > 3 else "").split(";"):
        if m and m not in mimes:
            mimes.append(m)
open(f"{stage}/mimetypes", "w").write(";".join(mimes) + ";")
PY
MIMES=$(cat "$STAGE/mimetypes")

# ---------------------------------------------------------------- Windows
# Imagen lateral del instalador: el icono sobre el gris de la app (al doble de tamaño, para
# pantallas con escalado).
python3 - "$STAGE/side.bmp" <<'PY'
import sys
from PIL import Image
W, H = 328, 628
im = Image.new("RGB", (W, H), (0x1d, 0x1d, 0x1d))
icon = Image.open("assets/kachiri.png").convert("RGBA").resize((176, 176), Image.LANCZOS)
im.paste(icon, ((W - 176) // 2, 150), icon)
im.save(sys.argv[1], "BMP")
PY

makensis -V2 -INPUTCHARSET UTF8 \
    "-DAPP_NAME=$NAME" "-DAPP_ID=$ID" "-DAPP_VERSION=$VERSION" "-DAPP_PUBLISHER=$PUBLISHER" \
    "-DAPP_DESC=$DESC_EN" "-DEXE=$ROOT/$WIN_EXE" "-DDOCS=$STAGE/docs" "-DICON=$ROOT/assets/kachiri.ico" \
    "-DSIDE_BMP=$STAGE/side.bmp" "-DEXTS=$STAGE/exts.nsh" "-DOUT=$DIST/$NAME-$VERSION-windows-setup.exe" \
    packaging/windows/installer.nsi

PORTABLE_NOTE="This \"data\" folder makes $NAME portable: settings, playlists and ratings are kept here
instead of in your user profile. Delete the folder and $NAME uses your user profile again.

Esta carpeta \"data\" hace que $NAME sea portable: los ajustes, las playlists y las estrellas se
guardan aquí en vez de en tu perfil de usuario. Si la borras, $NAME vuelve a usar tu perfil."

W=$STAGE/win/$NAME
mkdir -p "$W/data"
cp "$WIN_EXE" "$W/$ID.exe"
cp "$STAGE"/docs/* "$W/"
printf '%s\n' "$PORTABLE_NOTE" > "$W/data/portable.txt"
# Un .zip normal (Deflate), comprimido a fondo: lo abre el propio Explorador de Windows.
(cd "$STAGE/win" && 7z a -tzip -mm=Deflate -mx=9 -mfb=258 -mpass=15 -bso0 -bsp0 "$DIST/$NAME-$VERSION-windows-portable.zip" "$NAME")

# ---------------------------------------------------------------- Linux
# Árbol común de los paquetes: programa, entrada de escritorio e iconos.
T=$STAGE/tree
mkdir -p "$T/usr/bin" "$T/usr/share/applications"
install -m 755 "$LIN_BIN" "$T/usr/bin/$ID"
sed -e "s|@NAME@|$NAME|g; s|@ID@|$ID|g; s|@DESC_EN@|$DESC_EN|; s|@DESC_ES@|$DESC_ES|; s|@MIMES@|$MIMES|" \
    packaging/linux/app.desktop.in > "$T/usr/share/applications/$ID.desktop"
python3 - "$T/usr/share/icons/hicolor" "$ID" <<'PY'
import os, sys
from PIL import Image
base, appid = sys.argv[1:]
ico = Image.open("assets/kachiri.ico")
big = Image.open("assets/kachiri.png").convert("RGBA")
for s in (16, 24, 32, 48, 64, 128, 256):
    d = f"{base}/{s}x{s}/apps"
    os.makedirs(d, exist_ok=True)
    try:
        im = ico.ico.getimage((s, s)).convert("RGBA")   # los tamaños pequeños están dibujados aparte
    except Exception:
        im = big.resize((s, s), Image.LANCZOS)
    if im.size != (s, s):
        im = big.resize((s, s), Image.LANCZOS)
    im.save(f"{d}/{appid}.png")
PY

# .deb (Debian, Ubuntu, Mint…)
D=$STAGE/deb
mkdir -p "$D/DEBIAN" "$D/usr/share/doc/$ID"
cp -a "$T/usr" "$D/"
{
    echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
    echo "Upstream-Name: $NAME"
    echo
    echo "Files: *"
    echo "Copyright: 2026 $PUBLISHER"
    echo "License: Expat"
    sed -n '/^Permission is hereby/,$p' LICENSE | sed 's/^$/./; s/^/ /'
    echo
    echo "Comment: bundled libraries and their licenses are listed in THIRD-PARTY-LICENSES.txt.gz"
} > "$D/usr/share/doc/$ID/copyright"
gzip -9n < "$STAGE/docs/THIRD-PARTY-LICENSES.txt" > "$D/usr/share/doc/$ID/THIRD-PARTY-LICENSES.txt.gz"
cp "$STAGE/docs/README.txt" "$STAGE/docs/LEEME.txt" "$D/usr/share/doc/$ID/"
{
    echo "$ID ($VERSION-1) stable; urgency=medium"
    echo
    echo "  * Release $VERSION."
    echo
    echo " -- $MAINTAINER  $(date -R)"
} | gzip -9n > "$D/usr/share/doc/$ID/changelog.Debian.gz"
mkdir -p "$D/usr/share/man/man1"
sed -e "s|@NAME@|$NAME|g; s|@ID@|$ID|g; s|@VERSION@|$VERSION|g; s|@DESC_EN@|$DESC_EN|" packaging/linux/app.1.in \
    | gzip -9n > "$D/usr/share/man/man1/$ID.1.gz"
SIZE=$(du -sk "$D/usr" | cut -f1)
cat > "$D/DEBIAN/control" <<CTL
Package: $ID
Version: $VERSION-1
Section: sound
Priority: optional
Architecture: amd64
Maintainer: $MAINTAINER
Installed-Size: $SIZE
Depends: libc6 (>= 2.31), libasound2t64 | libasound2, libpipewire-0.3-0t64 | libpipewire-0.3-0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libfontconfig1, libegl1, libgl1
Recommends: pipewire, xdg-desktop-portal, libwayland-client0, libwayland-egl1
Description: $DESC_EN
 $NAME plays the music you keep on your own disk: point it at your music
 folders and search, sort, rate and shuffle everything, with playlists saved
 as plain .m3u8 files. It starts instantly, opens single audio files without
 loading the library, and answers to the keyboard's media keys.
 .
 It also syncs songs, playlists and ratings with $NAME for Android over a USB
 cable, and casts to speakers and TVs with Google Cast.
 .
 Formats: MP3, FLAC, WAV, Ogg Vorbis, Opus, M4A/AAC, ALAC and AIFF.
CTL
find "$D" -type d -exec chmod 755 {} +
find "$D/usr/share" -type f -exec chmod 644 {} +
dpkg-deb --root-owner-group -Zxz --build "$D" "$DIST/${ID}_${VERSION}-1_amd64.deb" > /dev/null

# .rpm (Fedora, Nobara, openSUSE…)
R=$STAGE/rpm
mkdir -p "$R"/{BUILD,RPMS,SPECS,SOURCES,BUILDROOT}
sed -e "s|@NAME@|$NAME|g; s|@ID@|$ID|g; s|@VERSION@|$VERSION|g; s|@DESC_EN@|$DESC_EN|; s|@PUBLISHER@|$PUBLISHER|g" \
    -e "s|@TREE@|$T|g; s|@DOCS@|$STAGE/docs|g" packaging/linux/app.spec.in > "$R/SPECS/$ID.spec"
rpmbuild --quiet -bb --target x86_64 --define "_topdir $R" --define "_rpmdir $DIST" --define "_buildhost $ID" \
    --define "_binary_payload w9.xzdio" \
    --define "_rpmfilename %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" "$R/SPECS/$ID.spec"

# Portable (.tar.xz): descomprimir y abrir.
L=$STAGE/lin/$NAME
mkdir -p "$L/data"
install -m 755 "$LIN_BIN" "$L/$ID"
cp "$STAGE"/docs/* "$L/"
cp assets/kachiri.png "$L/$ID.png"
printf '%s\n' "$PORTABLE_NOTE" > "$L/data/portable.txt"
XZ_OPT=-9e tar -C "$STAGE/lin" --owner=0 --group=0 -cJf "$DIST/$NAME-$VERSION-linux-x86_64.tar.xz" "$NAME"

rm -rf "$STAGE"
(cd "$DIST" && sha256sum * > SHA256SUMS.txt && ls -l)
