# Kachiri

A light, fast music player for the music you keep on your own disk. Windows and Linux (one
codebase, in Rust) and Android (Kotlin).

**Download:** [latest release](https://github.com/dusthandler/Kachiri/releases/latest) ·
[itch.io](https://dusthandler.itch.io/kachiri) (free; you can leave a tip there if you find it
useful)

![Kachiri playing a song from the library](docs/screenshot.png)

*Kachiri* (カチリ) is the Japanese onomatopoeia for the click of a button being pressed.

- **Your library, instantly.** Point Kachiri at your music folders and search, sort, rate and
  shuffle everything. It never moves, renames or changes your files on its own.
- **Take out what you don't want.** Right-click a song to remove it from the library (the file
  stays where it is, and you can put it back) or to send it to the trash.
- **Additive search.** Pin a search and type another: pinned searches add up.
- **Stars.** Rate songs from 1 to 5 and filter by rating. Ratings follow a song when you rename
  or move it.
- **Mix.** Turn on the LED of each list you want to hear together.
- **Playlists** are plain `.m3u8` files that any other player can read.
- **Opens single files at once.** Open an audio file with Kachiri and it starts playing before
  the library has even loaded. If Kachiri is already open, the file goes to that window.
- **Your music on your phone too.** Connect it with a USB cable and sync songs, playlists and
  stars with Kachiri for Android: from the computer to the phone, from the phone to the computer,
  or the latest changes on each side. You see what is going to happen before anything is copied,
  and nothing is ever deleted from your computer: it goes to the trash. No cloud, no account.
- **Cast** to speakers and TVs with Google Cast.
- **Media keys**, headset buttons and the system's "now playing" (SMTC on Windows, MPRIS on
  Linux).
- **Light.** One small executable, an OpenGL interface drawn only when something changes, and
  no audio device held while paused.
- English and Spanish.

Formats: MP3, FLAC, WAV, Ogg Vorbis, Opus, M4A/AAC, ALAC and AIFF. When casting, what speakers
can't play (ALAC, AIFF, above 96 kHz) is converted on the fly.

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

## Sync with your phone

1. Connect the phone with a USB cable, unlock it and choose **File transfer** in its USB
   notification.
2. Open Kachiri on the phone once, so that it sets up its folder.
3. On the computer, press **Sync with …** (bottom left) and choose how.

It works over MTP, the same way the file manager does, so there is nothing to enable on the phone
and nothing to install on the computer (on Linux, Kachiri speaks MTP itself: libmtp is not
needed). Songs go to `Music/Kachiri` on the phone's storage.

## Where your data lives

| | Settings | Playlists and ratings | Rebuildable |
|---|---|---|---|
| Windows | `%APPDATA%\Kachiri` | `%APPDATA%\Kachiri` | `%APPDATA%\Kachiri` |
| Linux | `~/.config/kachiri` | `~/.local/share/kachiri` | `~/.cache/kachiri`, `~/.local/state/kachiri` |
| Portable | `data` next to the program | same | same |

## Build

The desktop program is in `src`; the Android app, in `android` (see below).

```sh
cargo build --release                      # for the machine you are on
packaging/build.sh                         # everything that gets published, into dist/
```

`packaging/build.sh` cross-compiles the Windows program from Linux (`x86_64-pc-windows-gnu`,
mingw-w64), builds the Linux one against glibc 2.31 with `cargo-zigbuild`, and needs `makensis`
(NSIS 3), `dpkg-deb`, `rpmbuild` and Python 3 with Pillow. The application's name and
identifiers live in `src/app.rs`; the list of file types in `packaging/formats.tsv`.

The Android app builds with `./gradlew :app:assembleRelease` inside `android` (Android SDK 37.2 and
JDK 17 or later).

Tests: `cargo test`. The ones that need something connected are ignored by default:
`tools/test_linux_phone.sh` checks the USB code on Linux against a simulated phone
(`tools/fake_phone.py`, needs `vhci_hcd`), and `tools/fake_speaker.py` is a simulated Google Cast
speaker for the `cast` tests.

The code comments are in Spanish.

## License

MIT — see [LICENSE](LICENSE). The libraries Kachiri includes keep their own licenses; they are
listed, with their texts, in the `THIRD-PARTY-LICENSES.txt` file that ships with every download
(`packaging/third_party.py` generates it).

---

**Español:** Kachiri es un reproductor de música ligero y rápido para la música que guardas en
tu disco, para Windows, Linux y Android. Se sincroniza con el móvil por cable (canciones, playlists
y estrellas) y emite a altavoces con Google Cast. Software libre con licencia MIT.
