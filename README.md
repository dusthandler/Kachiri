# Kachiri

A light, fast music player for the music you keep on your own disk. Windows and Linux, one
codebase, written in Rust.

**Download:** [latest release](https://github.com/dusthandler/Kachiri/releases/latest) ·
[itch.io](https://dusthandler.itch.io/kachiri) (free; you can leave a tip there if you find it
useful)

![Kachiri playing a song from the library](docs/screenshot.png)

*Kachiri* (カチリ) is the Japanese onomatopoeia for the click of a button being pressed.

- **Your library, instantly.** Point Kachiri at your music folders and search, sort, rate and
  shuffle everything. It never moves, renames or changes your files.
- **Additive search.** Pin a search and type another: pinned searches add up.
- **Stars.** Rate songs from 1 to 5 and filter by rating. Ratings follow a song when you rename
  or move it.
- **Mix.** Turn on the LED of each list you want to hear together.
- **Playlists** are plain `.m3u8` files that any other player can read.
- **Opens single files at once.** Open an audio file with Kachiri and it starts playing before
  the library has even loaded. If Kachiri is already open, the file goes to that window.
- **Media keys**, headset buttons and the system's "now playing" (SMTC on Windows, MPRIS on
  Linux).
- **Light.** One small executable, an OpenGL interface drawn only when something changes, and
  no audio device held while paused.
- English and Spanish.

Formats: MP3, FLAC, WAV, Ogg Vorbis, Opus, M4A/AAC, ALAC and AIFF.

## Install

Get the files from the [latest release](https://github.com/dusthandler/Kachiri/releases/latest).

| System | File | Notes |
|---|---|---|
| Windows 10/11 (64-bit) | `Kachiri-x.y.z-windows-setup.exe` | Installs just for you (no admin rights) or for everyone on the computer. Adds the Start menu entry, "Open with" for audio files and an uninstaller, and can take you to Windows Settings to make it your default player. |
| Windows, portable | `Kachiri-x.y.z-windows-portable.zip` | Unpack and run. Keeps everything in the `data` folder next to the program. |
| Debian, Ubuntu, Mint | `kachiri_x.y.z-1_amd64.deb` | |
| Fedora, Nobara, openSUSE | `kachiri-x.y.z-1.x86_64.rpm` | |
| Linux, portable | `Kachiri-x.y.z-linux-x86_64.tar.xz` | Unpack and run `./kachiri`. Needs glibc 2.31 or later, PipeWire and ALSA libraries. |

The installers never change your default player on their own.

## Where your data lives

| | Settings | Playlists and ratings | Rebuildable |
|---|---|---|---|
| Windows | `%APPDATA%\Kachiri` | `%APPDATA%\Kachiri` | `%APPDATA%\Kachiri` |
| Linux | `~/.config/kachiri` | `~/.local/share/kachiri` | `~/.cache/kachiri`, `~/.local/state/kachiri` |
| Portable | `data` next to the program | same | same |

## Build

```sh
cargo build --release                      # for the machine you are on
packaging/build.sh                         # everything that gets published, into dist/
```

`packaging/build.sh` cross-compiles the Windows program from Linux (`x86_64-pc-windows-gnu`,
mingw-w64), builds the Linux one against glibc 2.31 with `cargo-zigbuild`, and needs `makensis`
(NSIS 3), `dpkg-deb`, `rpmbuild` and Python 3 with Pillow. The application's name and
identifiers live in `src/app.rs`; the list of file types in `packaging/formats.tsv`.

The code comments are in Spanish.

## License

MIT — see [LICENSE](LICENSE). The libraries Kachiri includes keep their own licenses; they are
listed, with their texts, in the `THIRD-PARTY-LICENSES.txt` file that ships with every download
(`packaging/third_party.py` generates it).

---

**Español:** Kachiri es un reproductor de música ligero y rápido para la música que guardas en
tu disco, para Windows y Linux. Software libre con licencia MIT.
