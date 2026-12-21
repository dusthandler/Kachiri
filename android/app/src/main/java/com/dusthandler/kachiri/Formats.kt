package com.dusthandler.kachiri

import java.io.File
import java.nio.charset.Charset

/*
 * Formatos de archivo compartidos con Kachiri de PC (src/library.rs). Lo que se escribe aquí lo
 * lee el PC al sincronizar, y al revés, así que cualquier cambio debe hacerse en los dos lados.
 *
 * En el móvil cada canción se identifica por su ruta dentro del almacenamiento compartido
 * ("Music/Kachiri/Artista/Disco/01 Canción.mp3"): es la "clave" de las estrellas y las playlists.
 */

const val M3U_TAG = "#KACHIRI"
const val M3U_FORMAT = "1"

/** Minúsculas y sin tildes, para buscar ("cancion" encuentra "Canción"). Igual que `fold` del PC. */
fun fold(s: String): String {
    val sb = StringBuilder(s.length)
    for (ch in s.lowercase()) {
        sb.append(
            when (ch) {
                'á', 'à', 'ä', 'â', 'ã', 'å' -> 'a'
                'é', 'è', 'ë', 'ê' -> 'e'
                'í', 'ì', 'ï', 'î' -> 'i'
                'ó', 'ò', 'ö', 'ô', 'õ' -> 'o'
                'ú', 'ù', 'ü', 'û' -> 'u'
                'ñ' -> 'n'
                'ç' -> 'c'
                else -> ch
            }
        )
    }
    return sb.toString()
}

/** Orden "natural": "2 canción" va antes que "10 canción". */
class NaturalKey(private val parts: List<Any>) : Comparable<NaturalKey> {
    override fun compareTo(other: NaturalKey): Int {
        val n = minOf(parts.size, other.parts.size)
        for (i in 0 until n) {
            val a = parts[i]
            val b = other.parts[i]
            val c = when {
                a is Long && b is Long -> a.compareTo(b)
                a is Long -> -1 // los números van antes que el texto, como en el PC
                b is Long -> 1
                else -> (a as String).compareTo(b as String)
            }
            if (c != 0) return c
        }
        return parts.size.compareTo(other.parts.size)
    }

    companion object {
        fun of(s: String): NaturalKey {
            val parts = ArrayList<Any>()
            val num = StringBuilder()
            val txt = StringBuilder()
            for (c in s.lowercase()) {
                if (c in '0'..'9') {
                    if (txt.isNotEmpty()) { parts.add(txt.toString()); txt.clear() }
                    num.append(c)
                } else {
                    if (num.isNotEmpty()) { parts.add(num.toString().toLongOrNull() ?: Long.MAX_VALUE); num.clear() }
                    txt.append(c)
                }
            }
            if (num.isNotEmpty()) parts.add(num.toString().toLongOrNull() ?: Long.MAX_VALUE)
            if (txt.isNotEmpty()) parts.add(txt.toString())
            return NaturalKey(parts)
        }
    }
}

/** Nombre válido para un archivo de playlist (mismas reglas que el PC). */
fun sanitizeName(name: String): String {
    val cleaned = name.map { if ("<>:\"/\\|?*".indexOf(it) >= 0 || it.isISOControl()) ' ' else it }.joinToString("")
    return cleaned.trim().trimEnd('.').trim().take(80)
}

private fun clean(s: String) = s.replace('\n', ' ').replace('\r', ' ')
private fun cleanTab(s: String) = s.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ')

fun decodeText(bytes: ByteArray): String {
    val b = if (bytes.size >= 3 && bytes[0] == 0xEF.toByte() && bytes[1] == 0xBB.toByte() && bytes[2] == 0xBF.toByte()) {
        bytes.copyOfRange(3, bytes.size)
    } else bytes
    val utf8 = Charsets.UTF_8.newDecoder()
    return try {
        utf8.decode(java.nio.ByteBuffer.wrap(b)).toString()
    } catch (_: java.nio.charset.CharacterCodingException) {
        String(b, Charset.forName("windows-1252")) // .m3u antiguos de Windows
    }
}

// ------------------------------------------------------------------------------- playlists

/** Una canción de una playlist: su clave y lo que la playlist sabe de ella (por si falta). */
data class Entry(
    val key: String,
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val durSec: Double? = null,
)

/** Lee una playlist .m3u8 de Kachiri (o de otro programa). Las rutas se devuelven tal cual. */
fun parseM3u(text: String): List<Entry> {
    val out = ArrayList<Entry>()
    var current = false
    var infDur: Double? = null
    var infText: String? = null
    var album: String? = null
    var title: String? = null
    var artist: String? = null
    for (raw in text.lineSequence()) {
        val line = raw.trim()
        if (line.isEmpty()) continue
        if (line.startsWith(M3U_TAG)) {
            val rest = line.substring(M3U_TAG.length)
            when {
                rest.startsWith(":") -> { current = rest.substring(1).trim() == M3U_FORMAT; continue }
                rest.startsWith("-TITLE:") -> { title = rest.substring(7).trim(); continue }
                rest.startsWith("-ARTIST:") -> { artist = rest.substring(8).trim(); continue }
            }
        }
        if (line.startsWith("#EXTALB:")) { album = line.substring(8).trim(); continue }
        if (line.startsWith("#EXTINF:")) {
            val rest = line.substring(8)
            val comma = rest.indexOf(',')
            if (comma >= 0) {
                infDur = rest.substring(0, comma).trim().toDoubleOrNull()?.takeIf { it > 0 }
                infText = rest.substring(comma + 1).trim()
            }
            continue
        }
        if (line.startsWith("#")) continue
        var t = title ?: ""
        var a = artist ?: ""
        if (title == null && infText != null) {
            val stem = line.substringAfterLast('/').substringAfterLast('\\').substringBeforeLast('.')
            val dash = infText.indexOf(" - ")
            if (!current && dash > 0 && infText != stem) {
                a = infText.substring(0, dash).trim()
                t = infText.substring(dash + 3).trim()
            } else {
                t = infText
            }
        }
        out.add(Entry(key = line.replace('\\', '/'), title = t, artist = a, album = album ?: "", durSec = infDur))
        infDur = null; infText = null; album = null; title = null; artist = null
    }
    return out
}

/** Escribe una playlist en el formato de Kachiri (el mismo que guarda el PC). */
fun formatM3u(entries: List<Entry>): String {
    val sb = StringBuilder("#EXTM3U\n$M3U_TAG:$M3U_FORMAT\n")
    for (e in entries) {
        if (e.album.isNotEmpty()) sb.append("#EXTALB:").append(clean(e.album)).append('\n')
        if (e.title.isNotEmpty()) {
            sb.append(M3U_TAG).append("-TITLE:").append(clean(e.title)).append('\n')
            if (e.artist.isNotEmpty()) sb.append(M3U_TAG).append("-ARTIST:").append(clean(e.artist)).append('\n')
            val info = if (e.artist.isEmpty()) e.title else "${e.artist} - ${e.title}"
            val d = e.durSec?.let { Math.round(it) } ?: -1
            sb.append("#EXTINF:").append(d).append(',').append(clean(info)).append('\n')
        }
        sb.append(e.key).append('\n')
    }
    return sb.toString()
}

// ------------------------------------------------------------------------------- estrellas

/**
 * Una puntuación. `stars` = 0 significa "quitadas": se guarda igualmente, con su fecha, para que
 * al sincronizar se sepa que se quitaron después de ponerlas en el otro lado.
 */
data class Rated(
    val stars: Int,
    val changed: Long, // milisegundos desde 1970; 0 = no se sabe (archivos antiguos)
    val durSec: Double?,
    val artist: String,
    val title: String,
)

const val RATINGS_HEADER = "# Kachiri ratings 2: stars, changed (unix ms), duration (s), artist, title, file"

/** Lee ratings.tsv (formato 2, o el 1 de Kachiri 1.0, que no llevaba fecha). */
fun parseRatings(text: String): MutableMap<String, Rated> {
    val map = HashMap<String, Rated>()
    var v2 = false
    for (line in text.lineSequence()) {
        if (line.startsWith("#")) {
            if (line.startsWith("# Kachiri ratings 2")) v2 = true
            continue
        }
        if (v2) {
            val f = line.split('\t', limit = 6)
            if (f.size < 6) continue
            val stars = f[0].toIntOrNull() ?: continue
            if (stars !in 0..5) continue
            map[f[5]] = Rated(stars, f[1].toLongOrNull() ?: 0, f[2].toDoubleOrNull(), f[3], f[4])
        } else {
            val f = line.split('\t', limit = 5)
            if (f.size < 5) continue
            val stars = f[0].toIntOrNull() ?: continue
            if (stars !in 1..5) continue
            map[f[4]] = Rated(stars, 0, f[1].toDoubleOrNull(), f[2], f[3])
        }
    }
    return map
}

fun formatRatings(map: Map<String, Rated>): String {
    val sb = StringBuilder(RATINGS_HEADER).append('\n')
    for ((k, r) in map.entries.sortedBy { it.key }) {
        sb.append(r.stars).append('\t')
            .append(r.changed).append('\t')
            .append(r.durSec?.let { String.format(java.util.Locale.ROOT, "%.1f", it) } ?: "").append('\t')
            .append(cleanTab(r.artist)).append('\t')
            .append(cleanTab(r.title)).append('\t')
            .append(cleanTab(k)).append('\n')
    }
    return sb.toString()
}

// ------------------------------------------------------------------- datos que deja el PC

/** Lo que el PC sabe de cada canción que copió (título, artista… tal como los muestra allí). */
data class PcMeta(val title: String, val artist: String, val album: String, val durSec: Double?)

const val PC_LIBRARY_HEADER = "# Kachiri library 1: file, title, artist, album, duration (s)"

fun parsePcLibrary(text: String): Map<String, PcMeta> {
    val map = HashMap<String, PcMeta>()
    for (line in text.lineSequence()) {
        if (line.startsWith("#") || line.isEmpty()) continue
        val f = line.split('\t', limit = 5)
        if (f.size < 5) continue
        map[f[0]] = PcMeta(f[1], f[2], f[3], f[4].toDoubleOrNull())
    }
    return map
}

/** Escribe de forma atómica (primero a un temporal y luego se renombra). */
fun writeAtomic(file: File, text: String) {
    file.parentFile?.mkdirs()
    val tmp = File(file.parentFile, file.name + ".tmp")
    tmp.writeText(text, Charsets.UTF_8)
    if (!tmp.renameTo(file)) {
        file.delete()
        if (!tmp.renameTo(file)) throw java.io.IOException("No se pudo guardar ${file.name}")
    }
}

// ------------------------------------------------------------------------------- filtros

enum class TagField { ANY, ARTIST, ALBUM }

data class FilterTag(val field: TagField, val text: String) {
    fun encode() = "${field.name.lowercase()}:$text"

    companion object {
        fun decode(s: String): FilterTag? {
            val i = s.indexOf(':')
            if (i < 0) return null
            val field = when (s.substring(0, i)) {
                "artist" -> TagField.ARTIST
                "album" -> TagField.ALBUM
                else -> TagField.ANY
            }
            val text = s.substring(i + 1).trim()
            return if (text.isEmpty()) null else FilterTag(field, text)
        }
    }
}

sealed class StarFilter {
    data object Any : StarFilter()
    data object Unrated : StarFilter()
    data class Exactly(val n: Int) : StarFilter()
    data class AtLeast(val n: Int) : StarFilter()

    fun accepts(stars: Int) = when (this) {
        Any -> true
        Unrated -> stars == 0
        is Exactly -> stars == n
        is AtLeast -> stars >= n
    }

    fun encode() = when (this) {
        Any -> "any"
        Unrated -> "none"
        is Exactly -> "eq$n"
        is AtLeast -> "ge$n"
    }

    companion object {
        fun decode(s: String?): StarFilter {
            if (s == null) return Any
            val n = s.drop(2).toIntOrNull()?.takeIf { it in 1..5 }
            return when {
                s == "none" -> Unrated
                s.startsWith("eq") && n != null -> Exactly(n)
                s.startsWith("ge") && n != null -> AtLeast(n)
                else -> Any
            }
        }
    }
}

enum class LibSort { FOLDER, TITLE, ARTIST, ALBUM, DURATION, RATING }

enum class Repeat { OFF, ALL, ONE }
