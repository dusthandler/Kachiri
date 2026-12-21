#!/usr/bin/env python3
"""Genera res/values/strings.xml (inglés) y res/values-es/strings.xml (español) desde una sola tabla,
para que los dos idiomas no se desincronicen. Uso: python3 tools/strings.py"""
import os, html
HERE = os.path.dirname(os.path.abspath(__file__))
RES = os.path.join(HERE, "..", "app", "src", "main", "res")

S = [
 ("app_name", "Kachiri", "Kachiri"),
 ("all_music", "All music", "Toda la música"),
 ("loose", "Opened files", "Abiertos ahora"),
 ("lists", "Lists", "Listas"),
 ("mix_count", "MIX · %1$d", "MEZCLA · %1$d"),
 ("more", "More options", "Más opciones"),
 ("shuffle_this", "Shuffle play", "Reproducir en aleatorio"),
 ("sort_folder", "Sort by folder", "Ordenar por carpetas"),
 ("sort_title", "Sort by title", "Ordenar por título"),
 ("sort_artist", "Sort by artist", "Ordenar por artista"),
 ("sort_album", "Sort by album", "Ordenar por álbum"),
 ("sort_length", "Sort by length", "Ordenar por duración"),
 ("sort_rating", "Sort by rating", "Ordenar por estrellas"),
 ("music_folders", "Music folders", "Carpetas de música"),
 ("sync_with_pc", "Sync with your computer", "Sincronizar con el PC"),
 ("about", "About Kachiri", "Acerca de Kachiri"),
 ("search_hint", "Search · Enter to pin it", "Buscar · Enter para fijarla"),
 ("search_more", "Add another search…", "Sumar otra búsqueda…"),
 ("clear", "Clear", "Borrar"),
 ("unrated", "Unrated", "Sin estrellas"),
 ("exactly", "exactly", "exactamente"),
 ("or_more", "or more", "o más"),
 ("all_songs", "All songs", "Todas las canciones"),
 ("not_on_phone", "That song isn't on this phone", "Esa canción no está en el móvil"),
 ("loading", "Loading your music…", "Cargando tu música…"),
 ("no_music_title", "No music yet", "Todavía no hay música"),
 ("no_music_body", "Copy songs to your phone's Music folder, or connect the phone to your computer and sync it from Kachiri for Windows or Linux.", "Copia canciones a la carpeta Música del móvil, o conecta el móvil al PC y sincronízalo desde Kachiri de PC."),
 ("no_match", "No song matches the filters", "Ninguna canción cumple los filtros"),
 ("empty_playlist_hint", "Empty playlist. Long-press a song to add it.", "Playlist vacía. Mantén pulsada una canción para añadirla."),
 ("playing_on", "Playing on %1$s", "Sonando en %1$s"),
 ("speaker", "the speaker", "el altavoz"),
 ("pause", "Pause", "Pausa"),
 ("play", "Play", "Reproducir"),
 ("next", "Next", "Siguiente"),
 ("previous", "Previous", "Anterior"),
 ("shuffle", "Shuffle", "Aleatorio"),
 ("repeat_off", "Repeat: off", "Repetir: no"),
 ("repeat_all", "Repeat: list", "Repetir: lista"),
 ("repeat_one", "Repeat: this song", "Repetir: esta canción"),
 ("permission_body", "Kachiri needs permission to see the music on this phone. It only reads it to play it: nothing is uploaded anywhere.", "Kachiri necesita permiso para ver la música de este móvil. Solo la lee para reproducirla: no la sube a ningún sitio."),
 ("permission_button", "Allow access to music", "Permitir el acceso a la música"),
 ("permission_settings", "Kachiri can't ask again. Allow «Music and audio» in the app's settings.", "Kachiri ya no puede volver a preguntar. Permite «Música y audio» en los ajustes de la app."),
 ("library_caps", "LIBRARY", "BIBLIOTECA"),
 ("playlists_caps", "PLAYLISTS", "PLAYLISTS"),
 ("new_playlist", "New playlist", "Nueva playlist"),
 ("new_playlist_dots", "New playlist…", "Nueva playlist…"),
 ("my_playlist", "My playlist", "Mi playlist"),
 ("create", "Create", "Crear"),
 ("no_playlists", "No playlists yet. Press + to create one.", "Aún no hay playlists. Pulsa + para crear una."),
 ("rename", "Rename", "Renombrar"),
 ("delete", "Delete", "Eliminar"),
 ("leds_off", "Turn off all LEDs", "Apagar todos los LEDs"),
 ("add_to_playlist", "Add to a playlist", "Añadir a una playlist"),
 ("filter_artist", "Filter by artist «%1$s»", "Filtrar por artista «%1$s»"),
 ("filter_album", "Filter by album «%1$s»", "Filtrar por álbum «%1$s»"),
 ("remove_from_playlist", "Remove from the playlist", "Quitar de la playlist"),
 ("already_in", "Already in «%1$s»", "Ya estaba en «%1$s»"),
 ("name_taken", "There is already a playlist called «%1$s»", "Ya existe una playlist llamada «%1$s»"),
 ("delete_playlist", "Delete «%1$s»?", "¿Eliminar «%1$s»?"),
 ("delete_playlist_body", "The playlist is deleted. The songs are not touched.", "Se borra la playlist. Las canciones no se tocan."),
 ("sync_body", "With Kachiri for Windows or Linux you can copy your music, playlists and ratings to this phone, and back.\n\n1. Connect the phone to the computer with a USB cable.\n2. In the phone's USB notification, choose «File transfer».\n3. In Kachiri on the computer, press «Sync with phone» and choose how: from the computer to the phone, from the phone to the computer, or the most recent changes on each side.\n\nThe music is copied to the Music/Kachiri folder on the phone.", "Con Kachiri de PC puedes pasar tu música, tus playlists y tus estrellas a este móvil, y al revés.\n\n1. Conecta el móvil al PC con un cable USB.\n2. En la notificación de USB del móvil, elige «Transferencia de archivos».\n3. En Kachiri de PC, pulsa «Sincronizar con el móvil» y elige cómo: del PC al móvil, del móvil al PC o lo más reciente de cada lado.\n\nLa música se copia en la carpeta Música/Kachiri del móvil."),
 ("about_body", "A light music player for the music you keep on your own devices, by DustHandler. Free and open source (MIT licence).\n\nCasts to speakers and displays with Google Cast. Built with Jetpack Media3 and Compose (Apache 2.0).", "Un reproductor ligero para la música que guardas en tus dispositivos, de DustHandler. Gratis y de código abierto (licencia MIT).\n\nEmite a altavoces y pantallas con Google Cast. Hecho con Jetpack Media3 y Compose (Apache 2.0)."),
 ("source_code", "Source code", "Código fuente"),
 ("rating", "Rating", "Estrellas"),
 ("filter_stars", "Filter by rating", "Filtrar por estrellas"),
 ("remove_filter", "Remove filter", "Quitar el filtro"),
 ("in_the_mix", "%1$s in the mix", "%1$s en la mezcla"),
 ("ok", "OK", "Aceptar"),
 ("cancel", "Cancel", "Cancelar"),
 ("close", "Close", "Cerrar"),
 ("folders_body", "Kachiri shows the music in the ticked folders (and their subfolders).", "Kachiri muestra la música de las carpetas marcadas (y de sus subcarpetas)."),
 ("nothing_playing", "Nothing playing", "Nada sonando"),
 ("cant_play", "Couldn't play «%1$s»", "No se pudo reproducir «%1$s»"),
]
P = [
 ("songs", {"one": "%d song", "other": "%d songs"}, {"one": "%d canción", "many": "%d canciones", "other": "%d canciones"}),
 ("stars", {"one": "%d star", "other": "%d stars"}, {"one": "%d estrella", "many": "%d estrellas", "other": "%d estrellas"}),
 ("added_to", {"one": "%1$d song added to «%2$s»", "other": "%1$d songs added to «%2$s»"}, {"one": "%1$d canción añadida a «%2$s»", "many": "%1$d canciones añadidas a «%2$s»", "other": "%1$d canciones añadidas a «%2$s»"}),
]

def esc(t):
    t = html.escape(t, quote=False).replace("'", "\\'").replace('"', '\\"').replace("\n", "\\n")
    return t

def write(folder, idx):
    os.makedirs(os.path.join(RES, folder), exist_ok=True)
    lines = ['<?xml version="1.0" encoding="utf-8"?>', "<!-- Generado por tools/strings.py: no editar a mano. -->", "<resources>"]
    for name, en, es in S:
        if idx == 1 and name == "app_name":
            continue
        fixed = ' translatable="false"' if name == "app_name" else ""
        lines.append(f'    <string name="{name}"{fixed}>{esc((en, es)[idx])}</string>')
    for name, en, es in P:
        lines.append(f'    <plurals name="{name}">')
        for q, t in (en, es)[idx].items():
            if q == "many" and folder in ("values-gl", "values-eu"):
                continue  # el gallego y el euskera no distinguen esa cantidad
            lines.append(f'        <item quantity="{q}">{esc(t)}</item>')
        lines.append("    </plurals>")
    lines.append("</resources>")
    open(os.path.join(RES, folder, "strings.xml"), "w", encoding="utf-8", newline="\n").write("\n".join(lines) + "\n")

write("values", 0)
# Catalán, gallego y euskera usan los textos en español, igual que Kachiri de PC.
for folder in ("values-es", "values-ca", "values-gl", "values-eu"):
    write(folder, 1)
print("ok:", len(S), "textos,", len(P), "plurales")
