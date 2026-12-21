package com.dusthandler.kachiri

import android.annotation.SuppressLint
import android.content.ContentUris
import android.content.Context
import android.content.SharedPreferences
import android.database.ContentObserver
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import java.util.UUID
import java.util.concurrent.Executors

/** Una canción del móvil. `key` es su ruta dentro del almacenamiento ("Music/Kachiri/…/x.mp3"). */
data class Track(
    val id: Long,
    val uri: Uri,
    val key: String,
    val title: String,
    val artist: String,
    val album: String,
    val durMs: Long,
    val mime: String,
    val size: Long,
    val modifiedSec: Long,
    val albumId: Long,
) {
    val stem: String get() = key.substringAfterLast('/').substringBeforeLast('.')
    val ext: String get() = key.substringAfterLast('.', "").lowercase()
    val folder: String get() = key.substringBeforeLast('/', "")
}

class Playlist(var name: String, var entries: MutableList<Entry>, var fileMtime: Long)

/** De dónde sale lo que suena: "Toda la música", una playlist o un audio suelto abierto desde fuera. */
object Source {
    const val LIBRARY = "*library*"
    const val LOOSE = "*loose*"
}

/**
 * Todo lo que Kachiri sabe y guarda: la biblioteca (de MediaStore), las estrellas, las playlists y
 * la configuración. El estado que pinta la interfaz es observable por Compose.
 *
 * Las estrellas y las playlists se guardan en Android/media/com.dusthandler.kachiri/, que es donde
 * las lee y las escribe Kachiri de PC cuando sincroniza por cable.
 */
@SuppressLint("StaticFieldLeak") // solo guarda el contexto de la aplicación
object Store {
    lateinit var app: Context
        private set
    lateinit var dataDir: File
        private set
    private lateinit var prefs: SharedPreferences
    private val io = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    // ----------------------------------------------------------------- estado observable
    var library by mutableStateOf<List<Track>>(emptyList())
        private set
    var loaded by mutableStateOf(false)
        private set
    var hasPermission by mutableStateOf(false)
    var playlists by mutableStateOf<List<Playlist>>(emptyList())
        private set
    /** Cambia cuando cambia el contenido de alguna playlist o alguna estrella. */
    var rev by mutableIntStateOf(0)
        private set
    var tags by mutableStateOf<List<FilterTag>>(emptyList())
        private set
    var starFilter by mutableStateOf<StarFilter>(StarFilter.Any)
        private set
    var sort by mutableStateOf(LibSort.ARTIST)
        private set
    var sortDesc by mutableStateOf(false)
        private set
    var mix by mutableStateOf<Set<String>>(emptySet())
        private set
    var shuffle by mutableStateOf(false)
        private set
    var repeat by mutableStateOf(Repeat.ALL)
        private set
    var view by mutableStateOf(Source.LIBRARY)
    var excluded by mutableStateOf<Set<String>>(emptySet())
        private set
    /** Lo que hay escrito en el buscador sin fijar: también filtra, como en el PC. */
    var liveFilter by mutableStateOf("")
    /** Mensaje corto para la barra inferior. */
    var message by mutableStateOf<String?>(null)

    // ----------------------------------------------------------------- índices
    @Volatile var byId: Map<Long, Track> = emptyMap()
        private set
    @Volatile var byKey: Map<String, Track> = emptyMap()
        private set
    private var ratings: MutableMap<String, Rated> = HashMap()
    private var ratingsStamp = 0L
    private var pcMeta: Map<String, PcMeta> = emptyMap()
    private var pcMetaStamp = 0L
    private var playlistsStamp = ""
    /** Audios abiertos desde otras apps (no son de la biblioteca). */
    val loose = LinkedHashMap<String, Track>()

    val ratingsFile get() = File(dataDir, "ratings.tsv")
    val playlistsDir get() = File(dataDir, "playlists")
    val syncDir get() = File(dataDir, "sync")

    fun init(context: Context) {
        if (::app.isInitialized) return
        app = context.applicationContext
        prefs = app.getSharedPreferences("kachiri", Context.MODE_PRIVATE)
        dataDir = app.externalMediaDirs.firstOrNull { it != null } ?: File(app.filesDir, "media")
        dataDir.mkdirs()
        // Que la galería y otros reproductores no indexen las playlists de Kachiri.
        File(dataDir, ".nomedia").let { if (!it.exists()) runCatching { it.createNewFile() } }
        playlistsDir.mkdirs()
        syncDir.mkdirs()
        ensureDeviceId()
        loadPrefs()
        reloadRatings(force = true)
        reloadPlaylists(force = true)
    }

    /** Identificador de este móvil para el PC (cada PC recuerda cómo quedó la última sincronización). */
    private fun ensureDeviceId() {
        val f = File(syncDir, "device.txt")
        if (f.exists()) return
        val text = "id=${UUID.randomUUID()}\nmodel=${Build.MANUFACTURER} ${Build.MODEL}\napp=${BuildConfig.VERSION_NAME}\n"
        runCatching { writeAtomic(f, text) }
    }

    // ----------------------------------------------------------------- configuración
    private fun loadPrefs() {
        tags = prefs.getString("tags", "")!!.split('\u0001').mapNotNull { FilterTag.decode(it) }
        starFilter = StarFilter.decode(prefs.getString("stars", "any"))
        sort = runCatching { LibSort.valueOf(prefs.getString("sort", "ARTIST")!!) }.getOrDefault(LibSort.ARTIST)
        sortDesc = prefs.getBoolean("sort_desc", false)
        mix = prefs.getStringSet("mix", emptySet())!!.toSet()
        shuffle = prefs.getBoolean("shuffle", false)
        repeat = runCatching { Repeat.valueOf(prefs.getString("repeat", "ALL")!!) }.getOrDefault(Repeat.ALL)
        // Los audios sueltos no se guardan: al volver a abrir la app esa lista ya no está.
        view = prefs.getString("view", null)?.takeIf { it != Source.LOOSE } ?: Source.LIBRARY
        excluded = prefs.getStringSet("excluded", DEFAULT_EXCLUDED)!!.toSet()
    }

    private val DEFAULT_EXCLUDED = setOf("Android/", "Ringtones/", "Notifications/", "Alarms/", "Recordings/")

    private fun saveTags() = prefs.edit().putString("tags", tags.joinToString("\u0001") { it.encode() }).apply()

    fun addTag(tag: FilterTag) {
        if (tag.text.isBlank()) return
        if (tags.any { it.field == tag.field && fold(it.text) == fold(tag.text) }) return
        tags = tags + tag
        saveTags()
    }

    fun removeTag(tag: FilterTag) { tags = tags - tag; saveTags() }
    fun clearTags() { tags = emptyList(); saveTags() }

    fun changeStarFilter(f: StarFilter) { starFilter = f; prefs.edit().putString("stars", f.encode()).apply() }

    fun changeSort(s: LibSort) {
        if (sort == s) sortDesc = !sortDesc else { sort = s; sortDesc = false }
        prefs.edit().putString("sort", sort.name).putBoolean("sort_desc", sortDesc).apply()
    }

    fun toggleMix(source: String) {
        mix = if (source in mix) mix - source else mix + source
        prefs.edit().putStringSet("mix", mix).apply()
    }

    fun clearMix() { mix = emptySet(); prefs.edit().putStringSet("mix", mix).apply() }

    fun changeShuffle(on: Boolean) { shuffle = on; prefs.edit().putBoolean("shuffle", on).apply() }
    fun changeRepeat(r: Repeat) { repeat = r; prefs.edit().putString("repeat", r.name).apply() }

    fun setViewTo(source: String) { view = source; prefs.edit().putString("view", source).apply() }

    fun changeExcluded(set: Set<String>) {
        excluded = set
        prefs.edit().putStringSet("excluded", set).apply()
        reloadLibrary()
    }

    fun saveResume(source: String, key: String, posMs: Long) {
        prefs.edit().putString("last_source", source).putString("last_key", key).putLong("last_pos", posMs).apply()
    }

    fun resume(): Triple<String, String, Long>? {
        val key = prefs.getString("last_key", null) ?: return null
        return Triple(prefs.getString("last_source", Source.LIBRARY)!!, key, prefs.getLong("last_pos", 0))
    }

    // ----------------------------------------------------------------- biblioteca
    private var observer: ContentObserver? = null
    private val reloadLater = Runnable { reloadLibrary() }

    /** Lee la biblioteca de MediaStore y vigila sus cambios (p. ej. canciones copiadas desde el PC). */
    fun startLibrary() {
        if (!hasPermission) return
        if (observer == null) {
            observer = object : ContentObserver(main) {
                override fun onChange(selfChange: Boolean) {
                    main.removeCallbacks(reloadLater)
                    main.postDelayed(reloadLater, 1500)
                }
            }
            app.contentResolver.registerContentObserver(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, true, observer!!)
        }
        reloadLibrary()
    }

    fun reloadLibrary() {
        if (!hasPermission) return
        val excl = excluded
        io.execute {
            val meta = loadPcMetaIfChanged()
            val list = runCatching { queryMediaStore(excl, meta) }.getOrElse { emptyList() }
            main.post {
                byId = list.associateBy { it.id }
                byKey = list.associateBy { it.key }
                library = list
                loaded = true
                rev++
                Playback.onLibraryChanged()
            }
        }
    }

    private fun loadPcMetaIfChanged(): Map<String, PcMeta> {
        val f = File(syncDir, "library.tsv")
        val stamp = if (f.exists()) f.lastModified() xor f.length() else 0
        if (stamp != pcMetaStamp) {
            pcMeta = if (f.exists()) runCatching { parsePcLibrary(f.readText()) }.getOrDefault(emptyMap()) else emptyMap()
            pcMetaStamp = stamp
        }
        return pcMeta
    }

    private fun queryMediaStore(excluded: Set<String>, meta: Map<String, PcMeta>): List<Track> {
        val q29 = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
        val coll = if (q29) MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL) else MediaStore.Audio.Media.EXTERNAL_CONTENT_URI
        val cols = mutableListOf(
            MediaStore.Audio.Media._ID, MediaStore.Audio.Media.TITLE, MediaStore.Audio.Media.ARTIST,
            MediaStore.Audio.Media.ALBUM, MediaStore.Audio.Media.DURATION, MediaStore.Audio.Media.MIME_TYPE,
            MediaStore.Audio.Media.SIZE, MediaStore.Audio.Media.DATE_MODIFIED, MediaStore.Audio.Media.ALBUM_ID,
            MediaStore.Audio.Media.DISPLAY_NAME,
        )
        if (q29) { cols += MediaStore.Audio.Media.RELATIVE_PATH; cols += MediaStore.Audio.Media.VOLUME_NAME } else cols += "_data"
        val root = Environment.getExternalStorageDirectory().absolutePath.trimEnd('/') + "/"
        val out = ArrayList<Track>()
        app.contentResolver.query(coll, cols.toTypedArray(), "${MediaStore.Audio.Media.IS_MUSIC} != 0", null, null)?.use { c ->
            val iId = c.getColumnIndexOrThrow(MediaStore.Audio.Media._ID)
            val iTitle = c.getColumnIndexOrThrow(MediaStore.Audio.Media.TITLE)
            val iArtist = c.getColumnIndexOrThrow(MediaStore.Audio.Media.ARTIST)
            val iAlbum = c.getColumnIndexOrThrow(MediaStore.Audio.Media.ALBUM)
            val iDur = c.getColumnIndexOrThrow(MediaStore.Audio.Media.DURATION)
            val iMime = c.getColumnIndexOrThrow(MediaStore.Audio.Media.MIME_TYPE)
            val iSize = c.getColumnIndexOrThrow(MediaStore.Audio.Media.SIZE)
            val iMod = c.getColumnIndexOrThrow(MediaStore.Audio.Media.DATE_MODIFIED)
            val iAlbumId = c.getColumnIndexOrThrow(MediaStore.Audio.Media.ALBUM_ID)
            val iName = c.getColumnIndexOrThrow(MediaStore.Audio.Media.DISPLAY_NAME)
            val iRel = if (q29) c.getColumnIndexOrThrow(MediaStore.Audio.Media.RELATIVE_PATH) else -1
            val iVol = if (q29) c.getColumnIndexOrThrow(MediaStore.Audio.Media.VOLUME_NAME) else -1
            val iData = if (!q29) c.getColumnIndexOrThrow("_data") else -1
            while (c.moveToNext()) {
                val id = c.getLong(iId)
                val key = if (q29) {
                    val rel = c.getString(iRel) ?: continue
                    val vol = c.getString(iVol) ?: MediaStore.VOLUME_EXTERNAL_PRIMARY
                    val path = rel + (c.getString(iName) ?: continue)
                    if (vol == MediaStore.VOLUME_EXTERNAL_PRIMARY) path else "$vol:$path"
                } else {
                    val data = c.getString(iData) ?: continue
                    if (data.startsWith(root)) data.substring(root.length) else data
                }
                if (excluded.any { key.startsWith(it) }) continue
                val m = meta[key]
                val unknown = MediaStore.UNKNOWN_STRING
                val tagArtist = c.getString(iArtist)?.takeIf { it != unknown } ?: ""
                val tagTitle = c.getString(iTitle) ?: ""
                val stem = key.substringAfterLast('/').substringBeforeLast('.')
                out += Track(
                    id = id,
                    uri = ContentUris.withAppendedId(coll, id),
                    key = key,
                    title = m?.title?.takeIf { it.isNotEmpty() } ?: tagTitle.ifEmpty { stem },
                    artist = m?.artist ?: tagArtist,
                    // MediaStore pone el nombre de la carpeta como álbum si la canción no lo tiene.
                    album = m?.album ?: (c.getString(iAlbum)?.takeIf { it != unknown } ?: ""),
                    durMs = c.getLong(iDur).takeIf { it > 0 } ?: m?.durSec?.let { (it * 1000).toLong() } ?: 0,
                    mime = c.getString(iMime) ?: "",
                    size = c.getLong(iSize),
                    modifiedSec = c.getLong(iMod),
                    albumId = c.getLong(iAlbumId),
                )
            }
        }
        out.sortWith(compareBy { NaturalKey.of(it.key) })
        return out
    }

    /** Carpetas con música del móvil (dos niveles), para elegir cuáles forman la biblioteca. */
    fun musicFolders(onResult: (List<Pair<String, Int>>) -> Unit) {
        io.execute {
            val all = runCatching { queryMediaStore(emptySet(), emptyMap()) }.getOrDefault(emptyList())
            val counts = LinkedHashMap<String, Int>()
            for (t in all) {
                val parts = t.key.split('/')
                val top = if (parts.size > 2) parts[0] + "/" + parts[1] + "/" else parts[0] + "/"
                counts[top] = (counts[top] ?: 0) + 1
            }
            val list = counts.entries.map { it.key to it.value }.sortedBy { NaturalKey.of(it.first) }
            main.post { onResult(list) }
        }
    }

    // ----------------------------------------------------------------- estrellas
    fun stars(key: String): Int = ratings[key]?.stars ?: 0

    fun setStars(t: Track, n: Int) {
        reloadRatings(force = false)
        val old = ratings[t.key]
        if ((old?.stars ?: 0) == n) return
        ratings[t.key] = Rated(n.coerceIn(0, 5), System.currentTimeMillis(), t.durMs / 1000.0, t.artist, t.title)
        rev++
        saveRatings()
    }

    private fun saveRatings() {
        val text = formatRatings(ratings)
        io.execute {
            runCatching {
                writeAtomic(ratingsFile, text)
                ratingsStamp = ratingsFile.lastModified() xor ratingsFile.length()
            }
        }
    }

    /** Vuelve a leer las estrellas si el archivo ha cambiado (por ejemplo, porque sincronizó el PC). */
    fun reloadRatings(force: Boolean) {
        val f = ratingsFile
        val stamp = if (f.exists()) f.lastModified() xor f.length() else 0
        if (!force && stamp == ratingsStamp) return
        ratings = if (f.exists()) runCatching { parseRatings(f.readText()) }.getOrElse { HashMap() } else HashMap()
        ratingsStamp = stamp
        if (::app.isInitialized) rev++
    }

    // ----------------------------------------------------------------- playlists
    fun reloadPlaylists(force: Boolean) {
        val files = playlistsDir.listFiles { f -> f.isFile && (f.name.endsWith(".m3u8", true) || f.name.endsWith(".m3u", true)) }
            ?.sortedBy { it.name.lowercase() } ?: emptyList()
        val stamp = files.joinToString("|") { "${it.name}:${it.lastModified()}:${it.length()}" }
        if (!force && stamp == playlistsStamp) return
        playlistsStamp = stamp
        playlists = files.map { f ->
            Playlist(f.nameWithoutExtension, parseM3u(decodeText(f.readBytes())).toMutableList(), f.lastModified())
        }.sortedBy { it.name.lowercase() }
        // Una playlist que ya no existe no puede seguir en la mezcla.
        val names = playlists.map { it.name }.toSet()
        val keep = mix.filter { it == Source.LIBRARY || it in names }.toSet()
        if (keep != mix) { mix = keep; prefs.edit().putStringSet("mix", mix).apply() }
        if (view != Source.LIBRARY && view != Source.LOOSE && view !in names) view = Source.LIBRARY
        rev++
    }

    /** Lo que se haya cambiado desde fuera (el PC al sincronizar) mientras Kachiri no estaba delante. */
    fun refreshFromDisk() {
        reloadRatings(force = false)
        reloadPlaylists(force = false)
        val f = File(syncDir, "library.tsv")
        val stamp = if (f.exists()) f.lastModified() xor f.length() else 0
        if (stamp != pcMetaStamp) reloadLibrary()
    }

    fun playlist(name: String) = playlists.firstOrNull { it.name == name }

    private fun fileOf(name: String) = File(playlistsDir, "$name.m3u8")

    private fun savePlaylist(p: Playlist) {
        val text = formatM3u(p.entries)
        val f = fileOf(p.name)
        io.execute {
            runCatching { writeAtomic(f, text) }
            main.post {
                p.fileMtime = f.lastModified()
                playlistsStamp = "" // que la próxima comprobación no la tome por un cambio de fuera
            }
        }
    }

    fun uniqueName(base: String): String {
        val b = sanitizeName(base).ifEmpty { "Playlist" }
        if (playlist(b) == null) return b
        var i = 2
        while (playlist("$b $i") != null) i++
        return "$b $i"
    }

    fun createPlaylist(name: String): Playlist {
        val p = Playlist(uniqueName(name), mutableListOf(), System.currentTimeMillis())
        playlists = (playlists + p).sortedBy { it.name.lowercase() }
        savePlaylist(p)
        rev++
        return p
    }

    fun renamePlaylist(p: Playlist, newName: String): Boolean {
        val n = sanitizeName(newName)
        if (n.isEmpty() || n == p.name) return false
        if (playlist(n) != null) return false
        val old = fileOf(p.name)
        val oldName = p.name
        p.name = n
        if (old.exists() && !old.renameTo(fileOf(n))) { p.name = oldName; return false }
        if (oldName in mix) { mix = mix - oldName + n; prefs.edit().putStringSet("mix", mix).apply() }
        if (view == oldName) setViewTo(n)
        playlists = playlists.sortedBy { it.name.lowercase() }
        playlistsStamp = ""
        rev++
        return true
    }

    fun deletePlaylist(p: Playlist) {
        fileOf(p.name).delete()
        playlists = playlists - p
        if (p.name in mix) toggleMix(p.name)
        if (view == p.name) setViewTo(Source.LIBRARY)
        playlistsStamp = ""
        rev++
    }

    /** Añade canciones a una playlist (las que ya estaban no se repiten). Devuelve cuántas entraron. */
    fun addToPlaylist(p: Playlist, tracks: List<Track>): Int {
        val have = p.entries.map { it.key }.toHashSet()
        val add = tracks.filter { it.key !in have && !it.key.startsWith("content:") }
        if (add.isEmpty()) return 0
        p.entries.addAll(add.map { Entry(it.key, it.title, it.artist, it.album, it.durMs / 1000.0) })
        savePlaylist(p)
        rev++
        return add.size
    }

    fun removeFromPlaylist(p: Playlist, index: Int) {
        if (index !in p.entries.indices) return
        p.entries.removeAt(index)
        savePlaylist(p)
        rev++
    }

    fun movePlaylistEntry(p: Playlist, from: Int, to: Int) {
        if (from !in p.entries.indices || to !in p.entries.indices || from == to) return
        val e = p.entries.removeAt(from)
        p.entries.add(to, e)
        savePlaylist(p)
        rev++
    }

    // ----------------------------------------------------------------- vistas y colas

    /** Las canciones de "Toda la música" que se ven, con los filtros y el orden elegidos. */
    fun libraryRows(): List<Track> {
        val live = liveFilter.trim()
        val terms = if (live.isEmpty()) tags else tags + FilterTag(TagField.ANY, live)
        val sf = starFilter
        val prepared = terms.map { t -> val f = fold(t.text.trim()); Triple(t.field, f.split(' ').filter { it.isNotEmpty() }, f) }
        val base = library.filter { sf.accepts(stars(it.key)) }
        val filtered = if (prepared.isEmpty()) base else base.filter { t ->
            val hay by lazy { fold("${t.title} ${t.artist} ${t.album} ${t.stem}") }
            prepared.any { (field, words, exact) ->
                when (field) {
                    TagField.ARTIST -> fold(t.artist) == exact
                    TagField.ALBUM -> fold(t.album) == exact
                    TagField.ANY -> words.all { hay.contains(it) }
                }
            }
        }
        return sorted(filtered)
    }

    private fun sorted(list: List<Track>): List<Track> {
        val pathKey = { t: Track -> NaturalKey.of(t.key) }
        val cmp: Comparator<Track> = when (sort) {
            LibSort.FOLDER -> compareBy(pathKey)
            LibSort.TITLE -> compareBy<Track>({ fold(it.title) }, { fold(it.artist) })
            LibSort.ARTIST -> compareBy<Track>({ it.artist.isEmpty() }, { fold(it.artist) }).thenBy(pathKey)
            LibSort.ALBUM -> compareBy<Track>({ it.album.isEmpty() }, { fold(it.album) }).thenBy(pathKey)
            LibSort.DURATION -> compareBy<Track>({ if (it.durMs > 0) it.durMs else Long.MAX_VALUE }, { fold(it.title) })
            LibSort.RATING -> compareBy<Track>({ 5 - stars(it.key) }, { it.artist.isEmpty() }, { fold(it.artist) }).thenBy(pathKey)
        }
        val s = list.sortedWith(cmp)
        return if (sortDesc) s.reversed() else s
    }

    /** Canciones que se pueden reproducir de una lista, en su orden. */
    fun queue(source: String, libRows: List<Track>? = null): List<Track> = when (source) {
        Source.LIBRARY -> libRows ?: libraryRows()
        Source.LOOSE -> loose.values.toList()
        else -> playlist(source)?.entries?.mapNotNull { byKey[it.key] } ?: emptyList()
    }

    /** La mezcla: las canciones de las listas con el LED encendido, sin repetir. */
    fun mixQueue(): List<Pair<String, Track>> {
        val sources = buildList {
            if (Source.LIBRARY in mix) add(Source.LIBRARY)
            playlists.forEach { if (it.name in mix) add(it.name) }
        }
        val seen = HashSet<String>()
        val out = ArrayList<Pair<String, Track>>()
        for (s in sources) for (t in queue(s)) if (seen.add(t.key)) out += s to t
        return out
    }

    /**
     * Un audio abierto desde otra app. Queda listo ya, con el nombre del archivo; el título, el artista
     * y la duración se leen aparte (`onRead` avisa cuando están).
     */
    fun addLoose(uri: Uri, name: String, mime: String, onRead: () -> Unit): String {
        val key = uri.toString()
        val id = loose[key]?.id ?: (-1L - loose.size)
        loose[key] = Track(id, uri, key, name, "", "", 0, mime, 0, 0, 0)
        rev++
        io.execute {
            val r = MediaMetadataRetriever()
            val read = runCatching {
                fun tag(k: Int) = r.extractMetadata(k)?.trim().orEmpty()
                r.setDataSource(app, uri)
                loose.getValue(key).copy(
                    title = tag(MediaMetadataRetriever.METADATA_KEY_TITLE).ifEmpty { name },
                    artist = tag(MediaMetadataRetriever.METADATA_KEY_ARTIST),
                    album = tag(MediaMetadataRetriever.METADATA_KEY_ALBUM),
                    durMs = tag(MediaMetadataRetriever.METADATA_KEY_DURATION).toLongOrNull() ?: 0,
                )
            }.getOrNull()
            runCatching { r.release() }
            main.post {
                if (read != null) { loose[key] = read; rev++ }
                onRead()
            }
        }
        return key
    }

    fun trackFor(source: String, key: String): Track? =
        if (source == Source.LOOSE) loose[key] else byKey[key]
}
