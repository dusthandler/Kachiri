@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.dusthandler.kachiri

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.LruCache
import android.util.Size
import androidx.media3.cast.Cast
import androidx.media3.cast.MediaItemConverter
import androidx.media3.common.MediaItem
import androidx.media3.common.util.BitmapLoader
import com.google.android.gms.cast.MediaInfo
import com.google.android.gms.cast.MediaQueueItem
import com.google.android.gms.common.images.WebImage
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.FileInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.concurrent.Executors

/** Carátulas: las que llevan las canciones dentro (o las que tiene MediaStore). */
object Art {
    /** La miniatura y la grande se guardan aparte: la clave es la canción y el tamaño pedido. */
    private val cache = object : LruCache<Pair<Long, Int>, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: Pair<Long, Int>, value: Bitmap) = value.byteCount
    }
    private val none = java.util.Collections.synchronizedSet(HashSet<Long>())
    const val SCHEME = "kachiri-art"
    const val SMALL = 128
    const val LARGE = 1024

    fun uriFor(t: Track): Uri = Uri.parse("$SCHEME://track/${t.id}")

    fun trackOf(uri: Uri): Track? {
        val id = uri.lastPathSegment?.toLongOrNull() ?: return null
        return Store.byId[id] ?: Store.loose.values.firstOrNull { it.id == id }
    }

    /** La que ya esté cargada; si aún no hay una de ese tamaño, sirve la miniatura mientras tanto. */
    fun cached(t: Track, size: Int): Bitmap? = cache.get(t.id to size) ?: cache.get(t.id to SMALL)
    fun knownMissing(t: Track) = t.id in none

    /** Carga la carátula (bloquea: llamar fuera del hilo principal). */
    fun load(t: Track, size: Int = 512): Bitmap? {
        cache.get(t.id to size)?.let { return it }
        if (t.id in none) return null
        val bmp = try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && t.id >= 0) {
                Store.app.contentResolver.loadThumbnail(t.uri, Size(size, size), null)
            } else embedded(t, size)
        } catch (_: Exception) {
            embedded(t, size)
        }
        if (bmp == null) none.add(t.id) else cache.put(t.id to size, bmp)
        return bmp
    }

    private fun embedded(t: Track, size: Int): Bitmap? = try {
        val r = MediaMetadataRetriever()
        try {
            r.setDataSource(Store.app, t.uri)
            r.embeddedPicture?.let { bytes ->
                val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
                var sample = 1
                while (o.outWidth / (sample * 2) >= size && o.outHeight / (sample * 2) >= size) sample *= 2
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
            }
        } finally {
            r.release()
        }
    } catch (_: Exception) {
        null
    }

    fun jpeg(t: Track): ByteArray? {
        val b = load(t, LARGE) ?: return null
        val out = ByteArrayOutputStream()
        b.compress(Bitmap.CompressFormat.JPEG, 88, out)
        return out.toByteArray()
    }

    fun forget() { cache.evictAll(); none.clear() }
}

/** Carga carátulas para la notificación y la pantalla de bloqueo. */
class ArtBitmapLoader : BitmapLoader {
    private val exec = MoreExecutors.listeningDecorator(Executors.newFixedThreadPool(2))

    override fun supportsMimeType(mimeType: String) = mimeType.startsWith("image/")

    override fun decodeBitmap(data: ByteArray): ListenableFuture<Bitmap> = exec.submit<Bitmap> {
        BitmapFactory.decodeByteArray(data, 0, data.size) ?: throw IOException("imagen no válida")
    }

    override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> = exec.submit<Bitmap> {
        val t = if (uri.scheme == Art.SCHEME) Art.trackOf(uri) else null
        t?.let { Art.load(it) } ?: throw IOException("sin carátula")
    }
}

/**
 * Pequeño servidor HTTP para emitir: el altavoz no recibe el sonido del móvil, sino una dirección
 * desde la que se descarga la canción. Solo escucha mientras hay una sesión de emisión, y cada
 * dirección lleva una clave aleatoria para que nadie más de la red pueda pedir archivos.
 */
object CastServer {
    private val token: String = ByteArray(12).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    private val pool = Executors.newCachedThreadPool()
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var server: ServerSocket? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var wakeLock: PowerManager.WakeLock? = null

    private val CASTABLE = mapOf(
        "mp3" to "audio/mpeg", "m4a" to "audio/mp4", "mp4" to "audio/mp4", "aac" to "audio/aac",
        "flac" to "audio/flac", "ogg" to "audio/ogg", "oga" to "audio/ogg", "opus" to "audio/ogg",
        "wav" to "audio/wav", "wave" to "audio/wav", "webm" to "audio/webm",
    )

    fun mimeFor(t: Track): String = CASTABLE[t.ext] ?: t.mime.ifEmpty { "audio/mpeg" }

    fun deviceName(): String? = runCatching {
        Cast.getSingletonInstance(Store.app).currentCastSession?.castDevice?.friendlyName
    }.getOrNull()

    @Synchronized
    private fun ensureStarted(): Int? {
        server?.let { if (!it.isClosed) return it.localPort }
        main.removeCallbacks(stopNow)
        // Abrir el puerto fuera del hilo principal (Android no deja usar la red en él).
        return pool.submit<Int?> {
            runCatching {
                val s = ServerSocket()
                s.reuseAddress = true
                s.bind(InetSocketAddress(0), 16)
                server = s
                Thread({ acceptLoop(s) }, "kachiri-cast-http").apply { isDaemon = true }.start()
                s.localPort
            }.getOrNull()
        }.get()
    }

    private val stopNow = Runnable {
        synchronized(this) {
            runCatching { server?.close() }
            server = null
        }
    }

    /** Se deja de servir un rato después de dejar de emitir (por si se vuelve enseguida). */
    fun stopLater() {
        main.removeCallbacks(stopNow)
        main.postDelayed(stopNow, 60_000)
    }

    fun mediaUrl(t: Track): String? {
        val port = ensureStarted() ?: return null
        val ip = localIp() ?: return null
        return "http://$ip:$port/$token/a/${t.id}.${t.ext.ifEmpty { "bin" }}"
    }

    fun artUrl(t: Track): String? {
        val port = server?.localPort ?: return null
        val ip = localIp() ?: return null
        return "http://$ip:$port/$token/i/${t.id}.jpg"
    }

    /** IPv4 del móvil en la wifi (o red por cable), que es por donde llegará el altavoz. */
    fun localIp(): String? {
        val cm = Store.app.getSystemService(ConnectivityManager::class.java)
        @Suppress("DEPRECATION")
        for (n in cm.allNetworks) {
            val caps = cm.getNetworkCapabilities(n) ?: continue
            if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) && !caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) continue
            val lp = cm.getLinkProperties(n) ?: continue
            lp.linkAddresses.map { it.address }.firstOrNull { it is Inet4Address && !it.isLoopbackAddress }?.let { return it.hostAddress }
        }
        return runCatching {
            NetworkInterface.getNetworkInterfaces().toList()
                .filter { it.isUp && !it.isLoopback && (it.name.startsWith("wlan") || it.name.startsWith("eth")) }
                .flatMap { it.inetAddresses.toList() }
                .firstOrNull { it is Inet4Address }?.hostAddress
        }.getOrNull()
    }

    /** Con la pantalla apagada, que el móvil no duerma la wifi mientras el altavoz pide la canción. */
    @Synchronized
    fun keepAwake(on: Boolean) {
        if (on) {
            if (wifiLock == null) {
                val wm = Store.app.getSystemService(Context.WIFI_SERVICE) as WifiManager
                // Hasta Android 13, el otro modo (LOW_LATENCY) no hace nada con la pantalla apagada; desde Android 14 son el mismo.
                @Suppress("DEPRECATION")
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "kachiri:cast").apply { setReferenceCounted(false); acquire() }
            }
            if (wakeLock == null) {
                val pm = Store.app.getSystemService(Context.POWER_SERVICE) as PowerManager
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kachiri:cast").apply { setReferenceCounted(false); acquire() }
            }
        } else {
            wifiLock?.let { if (it.isHeld) it.release() }
            wifiLock = null
            wakeLock?.let { if (it.isHeld) it.release() }
            wakeLock = null
        }
    }

    private fun acceptLoop(s: ServerSocket) {
        while (!s.isClosed) {
            val c = try { s.accept() } catch (_: IOException) { break }
            pool.execute { runCatching { handle(c) }; runCatching { c.close() } }
        }
    }

    private fun readHead(input: InputStream): String? {
        val buf = ByteArrayOutputStream()
        var last4 = 0
        while (buf.size() < 16 * 1024) {
            val b = input.read()
            if (b < 0) return null
            buf.write(b)
            last4 = (last4 shl 8) or b
            if (last4 == 0x0D0A0D0A) return buf.toString("ISO-8859-1")
        }
        return null
    }

    private fun handle(c: Socket) {
        c.soTimeout = 20_000
        c.tcpNoDelay = true
        val input = c.getInputStream()
        val out = c.getOutputStream()
        val head = readHead(input) ?: return
        val lines = head.split("\r\n")
        val parts = lines.first().split(' ')
        if (parts.size < 2) return
        val method = parts[0]
        val headers = lines.drop(1).mapNotNull { l -> l.indexOf(':').takeIf { it > 0 }?.let { l.substring(0, it).trim().lowercase() to l.substring(it + 1).trim() } }.toMap()
        if (method == "OPTIONS") {
            respond(out, "204 No Content", mapOf("Access-Control-Allow-Headers" to "Range, Content-Type", "Access-Control-Allow-Methods" to "GET, HEAD, OPTIONS"), null)
            return
        }
        if (method != "GET" && method != "HEAD") return respond(out, "405 Method Not Allowed", emptyMap(), null)
        val seg = parts[1].substringBefore('?').trim('/').split('/')
        if (seg.size != 3 || seg[0] != token) return respond(out, "404 Not Found", emptyMap(), null)
        val id = seg[2].substringBefore('.').toLongOrNull() ?: return respond(out, "404 Not Found", emptyMap(), null)
        val t = Store.byId[id] ?: Store.loose.values.firstOrNull { it.id == id } ?: return respond(out, "404 Not Found", emptyMap(), null)
        when (seg[1]) {
            "i" -> {
                val bytes = Art.jpeg(t) ?: return respond(out, "404 Not Found", emptyMap(), null)
                respond(out, "200 OK", mapOf("Content-Type" to "image/jpeg", "Content-Length" to bytes.size.toString()), if (method == "HEAD") null else bytes)
            }
            "a" -> serveFile(out, t, headers["range"], method == "HEAD")
            else -> respond(out, "404 Not Found", emptyMap(), null)
        }
    }

    private fun serveFile(out: OutputStream, t: Track, range: String?, headOnly: Boolean) {
        val pfd = Store.app.contentResolver.openFileDescriptor(t.uri, "r") ?: return respond(out, "404 Not Found", emptyMap(), null)
        pfd.use {
            val total = it.statSize.takeIf { s -> s >= 0 } ?: t.size
            var start = 0L
            var end = total - 1
            var partial = false
            if (range != null && range.startsWith("bytes=")) {
                val spec = range.removePrefix("bytes=").substringBefore(',').trim()
                val a = spec.substringBefore('-').trim()
                val b = spec.substringAfter('-', "").trim()
                if (a.isEmpty() && b.isNotEmpty()) {
                    start = (total - (b.toLongOrNull() ?: 0)).coerceAtLeast(0)
                } else {
                    start = a.toLongOrNull() ?: 0
                    if (b.isNotEmpty()) end = minOf(b.toLongOrNull() ?: end, total - 1)
                }
                if (start >= total || start > end) {
                    return respond(out, "416 Range Not Satisfiable", mapOf("Content-Range" to "bytes */$total"), null)
                }
                partial = true
            }
            val len = end - start + 1
            val hdr = LinkedHashMap<String, String>()
            hdr["Content-Type"] = mimeFor(t)
            hdr["Content-Length"] = len.toString()
            hdr["Accept-Ranges"] = "bytes"
            if (partial) hdr["Content-Range"] = "bytes $start-$end/$total"
            respond(out, if (partial) "206 Partial Content" else "200 OK", hdr, null)
            if (headOnly) return
            FileInputStream(it.fileDescriptor).use { fis ->
                val ch = fis.channel
                ch.position(start)
                val buf = ByteArray(64 * 1024)
                var left = len
                while (left > 0) {
                    val n = fis.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
                    if (n <= 0) break
                    out.write(buf, 0, n)
                    left -= n
                }
                out.flush()
            }
        }
    }

    private fun respond(out: OutputStream, status: String, headers: Map<String, String>, body: ByteArray?) {
        val sb = StringBuilder("HTTP/1.1 $status\r\n")
        sb.append("Access-Control-Allow-Origin: *\r\n")
        sb.append("Cache-Control: no-cache\r\n")
        sb.append("Connection: close\r\n")
        if (!headers.containsKey("Content-Length")) sb.append("Content-Length: ${body?.size ?: 0}\r\n")
        for ((k, v) in headers) sb.append(k).append(": ").append(v).append("\r\n")
        sb.append("\r\n")
        out.write(sb.toString().toByteArray(Charsets.ISO_8859_1))
        body?.let { out.write(it) }
        out.flush()
    }
}

/** Convierte las canciones de Kachiri en lo que entiende el altavoz (dirección, título, carátula). */
class CastConverter : MediaItemConverter {
    override fun toMediaQueueItem(mediaItem: MediaItem): MediaQueueItem {
        val ref = NowRef.parse(mediaItem.mediaId)
        val t = ref?.let { Store.trackFor(it.source, it.key) }
        val md = com.google.android.gms.cast.MediaMetadata(com.google.android.gms.cast.MediaMetadata.MEDIA_TYPE_MUSIC_TRACK)
        val url: String
        if (t != null) {
            md.putString(com.google.android.gms.cast.MediaMetadata.KEY_TITLE, t.title)
            if (t.artist.isNotEmpty()) md.putString(com.google.android.gms.cast.MediaMetadata.KEY_ARTIST, t.artist)
            if (t.album.isNotEmpty()) md.putString(com.google.android.gms.cast.MediaMetadata.KEY_ALBUM_TITLE, t.album)
            url = CastServer.mediaUrl(t) ?: ""
            CastServer.artUrl(t)?.let { if (!Art.knownMissing(t)) md.addImage(WebImage(Uri.parse(it))) }
        } else {
            url = ""
        }
        val info = MediaInfo.Builder(mediaItem.mediaId)
            .setContentUrl(url)
            .setStreamType(MediaInfo.STREAM_TYPE_BUFFERED)
            .setContentType(t?.let { CastServer.mimeFor(it) } ?: "audio/mpeg")
            .setMetadata(md)
            .apply { if (t != null && t.durMs > 0) setStreamDuration(t.durMs) }
            .setCustomData(JSONObject().put("mediaId", mediaItem.mediaId))
            .build()
        return MediaQueueItem.Builder(info).build()
    }

    override fun toMediaItem(mediaQueueItem: MediaQueueItem): MediaItem {
        val info = mediaQueueItem.media
        val id = info?.customData?.optString("mediaId")?.takeIf { it.isNotEmpty() } ?: info?.contentId ?: ""
        return NowRef.parse(id)?.let { Playback.mediaItem(it) } ?: MediaItem.Builder().setMediaId(id).build()
    }
}
