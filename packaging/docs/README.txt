KACHIRI - a light, fast music player
====================================
(En español: LEEME.txt)   The app speaks English or Spanish: switch at the bottom left.

Installing
- Windows: run the installer (Kachiri-...-windows-setup.exe). It asks whether to install just
  for you (no permissions needed) or for everyone on the computer (Windows asks for
  administrator permission). It adds Kachiri to the Start menu and to "Open with" for your audio
  files, and it uninstalls from Settings > Apps like any other program.
  It does not change your default player on its own: on the last screen you can tick "Make it
  my default music player" and Windows Settings opens for you to choose it. You can also do it
  later in Settings > Apps > Default apps > Kachiri.
  If Windows says "Windows protected your PC", that is because the installer is not signed:
  click "More info" > "Run anyway".
- Linux: install the package for your distribution (.deb for Debian, Ubuntu and Mint; .rpm for
  Fedora, Nobara and openSUSE). Kachiri shows up in the applications menu and in "Open with".
- Portable version (the Windows .zip or the Linux .tar.xz): unpack it and open Kachiri. It
  installs nothing and is not listed under "Open with"; everything is stored in the "data"
  folder next to the program.

Getting started
- The first time, Kachiri asks where you keep your music ("Choose music folder"). It scans that
  folder and its subfolders. It never moves, renames or changes your files on its own.
- Playlists are saved automatically as .m3u8 files, readable by any other player.

Where Kachiri keeps its data
- Windows: %APPDATA%\Kachiri (settings, playlists, ratings).
- Linux: ~/.config/kachiri (settings), ~/.local/share/kachiri (playlists and ratings),
  ~/.cache/kachiri and ~/.local/state/kachiri (things that can be rebuilt).
- Portable: the "data" folder next to the program.
- "Open playlists folder" (bottom left) takes you there.

All music
- Search by title, artist, album or file name (Ctrl+F). Press Enter to pin a search and type
  another: pinned searches ADD UP ("avenged" + "sum 41" = songs by both).
- Click a column header to sort. "Shuffle" plays what the list shows at random.
- Drag a folder or a single song onto the window to add it to All music. "Folders" shows where
  everything comes from and lets you remove sources.
- Right-click a song > "Remove..." (or press Delete) and choose: remove it from All music (the
  file stays in its folder and in your playlists, and "Folders" lets you put it back) or move it
  to the trash. It works with several selected songs too.

Stars
- Hover the star column and click to rate 1 to 5 (click the same star to clear). Keys 0-5 rate
  the selected songs. The "Stars" button filters: 3 or more, exactly 3, unrated...
- Ratings follow a song if you rename or move it.

Mix (the LED dots on the left)
- Turn on the LED of every list you want to hear together. While any LED is on, the next song
  comes from that mix, never repeating a file.

Playlists
- Drag files or folders onto the window, drag songs onto a playlist on the left to copy them,
  drag inside a list to reorder. Right-click for more.

Opening a single audio file ("Open with")
- With Kachiri installed: right-click an audio file > Open with > Kachiri. Pick "Always" there
  and a double click is enough.
- You can also drag the file onto Kachiri's icon.
- It starts playing at once, before your library has even loaded, and shows up at the top left
  under "Open now" with the file's name. It is temporary: it goes away when you quit Kachiri,
  unless you "Save as playlist". If Kachiri is already open, the file plays in that window.

Syncing with your phone (Kachiri for Android)
- Connect the phone with a USB cable, unlock it and, in its USB notification, choose
  "File transfer". The first time, open Kachiri on the phone.
- Press "Sync with..." (bottom left) and choose:
    From PC to phone: the phone ends up the same as this computer.
    From phone to PC: brings what is new, changed or deleted on the phone.
    Latest from each side: every change goes to the other side.
- You always see first what is going to be done. Songs, playlists and stars are synced.
- Nothing is ever deleted from the computer: what is left over or replaced goes to the trash.
- You can stop or unplug halfway: what was copied stays, and next time it goes on from there.
- No internet, no accounts and nothing else to install.

Casting to a speaker or TV (Google Cast)
- Press the button next to the volume and choose the speaker. It has to be on the same network
  as this computer. The song goes on from where it was, and the volume becomes the speaker's.
- To come back, press it again and choose "This computer".
- The speaker takes the music from this computer: if you close Kachiri, it stops.
- The first time, Windows asks whether Kachiri may use the network: press Allow. On Linux, if you
  have a firewall, you may need to allow it yourself.

Media keys
- Play/pause, next and previous keys, and headset buttons, control Kachiri even when minimized.

Formats: MP3, FLAC, WAV, OGG (Vorbis and Opus), OPUS (WhatsApp/Telegram voice notes), M4A/AAC,
ALAC and AIFF.

Shortcuts
  Space            play / pause            Ctrl + Left/Right   previous / next song
  Left/Right       back / forward 5 s      Enter               play the selected song
  Delete           remove selected songs   Ctrl + A            select all
  F2               rename the playlist     Ctrl + F            search All music
  0 to 5           rate the selected songs

OBS
- Sources > + > "Application Audio Capture" > Window: "[kachiri.exe]: Kachiri".

License
- Kachiri is free software under the MIT license (LICENSE.txt). The libraries it includes and
  their licenses are listed in THIRD-PARTY-LICENSES.txt.
