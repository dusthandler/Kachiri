@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.dusthandler.kachiri

import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.ForwardingSimpleBasePlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlin.random.Random

/** Qué suena: de qué lista viene y qué canción es. */
data class NowRef(val source: String, val key: String) {
    val mediaId: String get() = "$source\n$key"

    companion object {
        fun parse(mediaId: String): NowRef? {
            val i = mediaId.indexOf('\n')
            return if (i < 0) null else NowRef(mediaId.substring(0, i), mediaId.substring(i + 1))
        }
    }
}

/**
 * La cola de Kachiri, igual que en el PC: la decide Kachiri (lista que se ve o mezcla de LEDs,
 * aleatorio sin repetir, repetir), no el reproductor.
 *
 * Al reproductor (local o el altavoz al emitir) solo se le pasa la canción actual y la siguiente:
 * así el paso de una a otra no tiene cortes, y el altavoz no recibe una cola de mil canciones (los
 * mensajes de Google Cast tienen un tamaño máximo).
 */
object Playback {
    private var kplayer: KachiriPlayer? = null
    private val main = Handler(Looper.getMainLooper())
    private val random = Random(System.nanoTime())

    var now by mutableStateOf<NowRef?>(null)
        private set
    var isPlaying by mutableStateOf(false)
        private set
    var isBuffering by mutableStateOf(false)
        private set
    /** Nombre del altavoz al que se está emitiendo, o null si suena en el móvil. */
    var castDevice by mutableStateOf<String?>(null)
        private set
    var ready by mutableStateOf(false)
        private set
    /** Cambia cuando la posición da un salto o se sabe la duración (con la música en pausa, es cuando hay que mirarla). */
    var moved by mutableIntStateOf(0)
        private set
    /** Volumen del altavoz al emitir: actual y máximo. */
    var castVolume by mutableStateOf(0 to 20)
        private set
    /** Cambia cuando se pasa de canción a mano (la lista la centra en pantalla, como en el PC). */
    var jump by mutableIntStateOf(0)
        private set

    private var upcoming: NowRef? = null
    private val history = ArrayList<NowRef>()
    private val shufflePlayed = HashSet<String>()

    val player: Player? get() = kplayer
    private val inner: Player? get() = kplayer?.inner

    fun attach(p: KachiriPlayer) {
        kplayer = p
        p.inner.addListener(listener)
        ready = true
        applyRepeat()
        restore()
    }

    fun detach() {
        saveResume()
        kplayer?.inner?.removeListener(listener)
        kplayer = null
        ready = false
        isPlaying = false
    }

    // ----------------------------------------------------------------- elementos

    fun mediaItem(ref: NowRef): MediaItem? {
        val t = Store.trackFor(ref.source, ref.key) ?: return null
        return MediaItem.Builder()
            .setMediaId(ref.mediaId)
            .setUri(t.uri)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(t.title)
                    .setArtist(t.artist.ifEmpty { null })
                    .setAlbumTitle(t.album.ifEmpty { null })
                    .setArtworkUri(Art.uriFor(t))
                    .setDurationMs(t.durMs.takeIf { it > 0 })
                    .setIsPlayable(true)
                    .setIsBrowsable(false)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                    .build(),
            )
            .build()
    }

    fun currentTrack(): Track? = now?.let { Store.trackFor(it.source, it.key) }

    // ----------------------------------------------------------------- cola

    /** Cola activa para una lista: la propia lista, o la mezcla si hay LEDs encendidos. */
    private fun activeQueue(source: String): List<Pair<String, Track>> =
        if (Store.mix.isEmpty() || source == Source.LOOSE) Store.queue(source).map { source to it }
        else Store.mixQueue()

    private fun positionIn(q: List<Pair<String, Track>>, ref: NowRef): Int? {
        val i = q.indexOfFirst { it.first == ref.source && it.second.key == ref.key }
        if (i >= 0) return i
        val j = q.indexOfFirst { it.second.key == ref.key }
        return if (j >= 0) j else null
    }

    private fun pickNext(from: NowRef, auto: Boolean): NowRef? {
        val q = activeQueue(from.source)
        if (q.isEmpty()) return null
        val repeatAll = Store.repeat == Repeat.ALL
        val cur = positionIn(q, from)
        return if (Store.shuffle) {
            var cands = q.indices.filter { it != cur && q[it].second.key !in shufflePlayed }
            if (cands.isEmpty()) {
                if (!repeatAll && auto) return null
                shufflePlayed.clear()
                shufflePlayed.add(from.key)
                cands = q.indices.filter { it != cur }.ifEmpty { q.indices.toList() }
            }
            val (s, t) = q[cands[random.nextInt(cands.size)]]
            NowRef(s, t.key)
        } else {
            val n = q.size
            val (s, t) = when {
                cur != null && cur + 1 < n -> q[cur + 1]
                cur != null && auto && !repeatAll -> return null
                else -> q[0]
            }
            NowRef(s, t.key)
        }
    }

    /** Empieza a reproducir una canción de una lista. */
    fun play(source: String, key: String, startMs: Long = 0, playNow: Boolean = true) {
        val p = inner ?: return
        val ref = NowRef(source, key)
        val item = mediaItem(ref) ?: return
        markNow(ref)
        upcoming = pickNext(ref, auto = true)
        val items = listOfNotNull(item, upcoming?.let { mediaItem(it) })
        // El altavoz carga la canción sonando o en pausa según esté en ese momento; si la orden de reproducir
        // le llega después, mientras aún carga, la ignora.
        if (castDevice != null) p.playWhenReady = playNow
        p.setMediaItems(items, 0, startMs)
        p.prepare()
        p.playWhenReady = playNow
        kplayer?.refresh()
    }

    /** Reproducir una lista desde el principio (o en aleatorio si está activado). */
    fun playList(source: String) {
        val q = activeQueue(source)
        if (q.isEmpty()) return
        shufflePlayed.clear()
        val (s, t) = if (Store.shuffle) q[random.nextInt(q.size)] else q[0]
        play(s, t.key)
    }

    private fun markNow(ref: NowRef) {
        now = ref
        if (history.lastOrNull() != ref) history.add(ref)
        if (history.size > 500) history.subList(0, history.size - 500).clear()
        if (Store.shuffle) shufflePlayed.add(ref.key)
    }

    fun toggle() {
        val p = inner ?: return
        when {
            p.isPlaying -> p.pause()
            p.mediaItemCount > 0 -> {
                if (p.playbackState == Player.STATE_IDLE) p.prepare()
                if (p.playbackState == Player.STATE_ENDED) p.seekTo(p.currentMediaItemIndex, 0)
                p.play()
            }
            now != null -> now?.let { play(it.source, it.key) }
            else -> playList(Store.view)
        }
    }

    fun next() {
        val p = inner ?: return
        jump++
        val cur = now ?: return playList(Store.view)
        val target = upcoming ?: pickNext(cur, auto = false) ?: return
        // En un altavoz se carga de nuevo: tarda igual, y así su cola vuelve a empezar.
        val ready = p.currentMediaItemIndex + 1
        if (castDevice == null && ready < p.mediaItemCount && p.getMediaItemAt(ready).mediaId == target.mediaId) {
            p.seekToNextMediaItem() // ya estaba preparada: sin espera
            p.playWhenReady = true
        } else {
            play(target.source, target.key)
        }
    }

    fun prev() {
        val p = inner ?: return
        val cur = now ?: return
        jump++
        if (p.currentPosition > 3000) {
            p.seekTo(0)
            return
        }
        if (Store.shuffle && history.size >= 2) {
            history.removeAt(history.lastIndex)
            val back = history.removeAt(history.lastIndex)
            return play(back.source, back.key)
        }
        val q = activeQueue(cur.source)
        if (q.isEmpty()) return
        val i = positionIn(q, cur)
        val (s, t) = if (i == null) q[0] else q[(i + q.size - 1) % q.size]
        play(s, t.key)
    }

    fun seekTo(ms: Long) { inner?.seekTo(ms) }

    fun setShuffle(on: Boolean) {
        Store.changeShuffle(on)
        shufflePlayed.clear()
        now?.let { shufflePlayed.add(it.key) }
        queueChanged()
        kplayer?.refresh()
    }

    fun cycleRepeat() {
        Store.changeRepeat(
            when (Store.repeat) {
                Repeat.OFF -> Repeat.ALL
                Repeat.ALL -> Repeat.ONE
                Repeat.ONE -> Repeat.OFF
            },
        )
        applyRepeat()
        queueChanged()
        kplayer?.refresh()
    }

    fun setRepeat(r: Repeat) {
        Store.changeRepeat(r)
        applyRepeat()
        queueChanged()
        kplayer?.refresh()
    }

    private fun applyRepeat() {
        inner?.repeatMode = if (Store.repeat == Repeat.ONE) Player.REPEAT_MODE_ONE else Player.REPEAT_MODE_OFF
    }

    private val refreshUpcoming = Runnable {
        val p = inner ?: return@Runnable
        val cur = now ?: return@Runnable
        if (p.mediaItemCount == 0) return@Runnable
        // En aleatorio, si la siguiente que ya estaba elegida sigue valiendo, se mantiene.
        val keep = upcoming?.takeIf { u ->
            Store.shuffle && u.key !in shufflePlayed && activeQueue(cur.source).any { it.first == u.source && it.second.key == u.key }
        }
        val next = keep ?: pickNext(cur, auto = true)
        val at = p.currentMediaItemIndex + 1
        val n = p.mediaItemCount
        val have = if (at < n) p.getMediaItemAt(at).mediaId else null
        upcoming = next
        if (have == next?.mediaId) return@Runnable
        val item = next?.let { mediaItem(it) }
        when {
            item == null -> if (at < n) p.removeMediaItems(at, n)
            at < n -> p.replaceMediaItems(at, n, listOf(item))
            else -> p.addMediaItem(item)
        }
    }

    /**
     * Si la emisión se corta desde el altavoz (alguien lo para, o le ponen otra cosa), no devuelve la
     * cola: se deja preparada en el móvil la misma canción, en pausa y por donde iba.
     */
    private val backToPhone = Runnable {
        val p = inner ?: return@Runnable
        val cur = now ?: return@Runnable
        if (castDevice == null && p.mediaItemCount == 0) play(cur.source, cur.key, p.currentPosition, playNow = false)
    }

    /** Han cambiado los filtros, los LEDs, las playlists o el modo: recalcular la siguiente. */
    fun queueChanged() {
        main.removeCallbacks(refreshUpcoming)
        main.postDelayed(refreshUpcoming, 300)
    }

    fun onLibraryChanged() {
        queueChanged()
        if (now == null) restore()
    }

    // ----------------------------------------------------------------- eventos del reproductor

    private val listener = object : Player.Listener {
        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val p = inner ?: return
            val ref = mediaItem?.mediaId?.let { NowRef.parse(it) } ?: return
            if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT) return
            // Al poner canciones nuevas, play() ya la ha apuntado y ha dejado preparada la siguiente. Si es
            // otra, el altavoz ha cambiado por su cuenta: se le sigue, para enseñar siempre lo que suena.
            if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_PLAYLIST_CHANGED && ref == now) return
            if (ref != now) markNow(ref)
            // Lo que ya sonó sobra; detrás de la actual va la siguiente que toque. En un altavoz no se quita:
            // el receptor de Google pierde la cuenta de por dónde va, y salta una canción o se calla.
            val idx = p.currentMediaItemIndex
            if (idx > 0 && castDevice == null) p.removeMediaItems(0, idx)
            main.removeCallbacks(refreshUpcoming)
            refreshUpcoming.run()
            saveResume()
        }

        override fun onEvents(player: Player, events: Player.Events) {
            if (events.containsAny(Player.EVENT_POSITION_DISCONTINUITY, Player.EVENT_TIMELINE_CHANGED, Player.EVENT_PLAYBACK_STATE_CHANGED)) moved++
        }

        override fun onDeviceVolumeChanged(volume: Int, muted: Boolean) = readVolume()

        override fun onPlaybackStateChanged(state: Int) {
            isBuffering = state == Player.STATE_BUFFERING
            if (state == Player.STATE_ENDED) {
                // Fin de la lista: parar y dejar preparada la primera canción, como en el PC.
                val cur = now ?: return
                val first = activeQueue(cur.source).firstOrNull()
                shufflePlayed.clear()
                if (first != null) main.post { play(first.first, first.second.key, playNow = false) }
            }
        }

        override fun onIsPlayingChanged(playing: Boolean) {
            isPlaying = playing
            if (!playing) saveResume()
            CastServer.keepAwake(playing && castDevice != null)
        }

        override fun onDeviceInfoChanged(deviceInfo: DeviceInfo) {
            readVolume()
            castDevice = if (deviceInfo.playbackType == DeviceInfo.PLAYBACK_TYPE_REMOTE) CastServer.deviceName() ?: "" else null
            CastServer.keepAwake(isPlaying && castDevice != null)
            if (castDevice == null) {
                main.removeCallbacks(backToPhone)
                main.postDelayed(backToPhone, 500)
            }
        }

        override fun onPlayerError(e: PlaybackException) {
            currentTrack()?.let { Store.message = Store.app.getString(R.string.cant_play, it.title) }
            // Una canción que no se puede abrir no para la música: se pasa a la siguiente.
            main.postDelayed({
                val p = inner ?: return@postDelayed
                if (p.playerError != null) {
                    val cur = now
                    val target = upcoming ?: cur?.let { pickNext(it, auto = true) }
                    if (target != null && target != cur) play(target.source, target.key)
                }
            }, 800)
        }
    }

    private fun readVolume() {
        val p = inner ?: return
        castVolume = p.deviceVolume to (p.deviceInfo.maxVolume.takeIf { it > 0 } ?: 20)
    }

    fun setCastVolume(v: Int) {
        inner?.setDeviceVolume(v, 0)
    }

    // ----------------------------------------------------------------- reanudar

    fun saveResume() {
        val ref = now ?: return
        val pos = inner?.currentPosition ?: 0
        if (ref.source == Source.LOOSE) return
        Store.saveResume(ref.source, ref.key, pos)
    }

    /** Al abrir, dejar preparada la última canción donde se quedó (sin sonar). */
    private fun restore() {
        val p = inner ?: return
        if (now != null || p.mediaItemCount > 0) return
        val (source, key, pos) = Store.resume() ?: return
        if (Store.trackFor(source, key) == null) return
        play(source, key, pos, playNow = false)
    }

    /** Para reanudar desde fuera (auriculares, notificación tras reiniciar). */
    fun resumptionItem(): Pair<MediaItem, Long>? {
        val (source, key, pos) = Store.resume() ?: return null
        val item = mediaItem(NowRef(source, key)) ?: return null
        return item to pos
    }

    /** Un mando externo (Android Auto, reanudar) pide reproducir ciertas canciones. */
    fun playFromController(items: List<MediaItem>, startIndex: Int, startMs: Long) {
        val idx = startIndex.coerceIn(0, (items.size - 1).coerceAtLeast(0))
        val ref = items.getOrNull(idx)?.mediaId?.let { NowRef.parse(it) } ?: return
        play(ref.source, ref.key, if (startMs == C.TIME_UNSET) 0 else startMs, playNow = inner?.playWhenReady ?: false)
    }

    // ----------------------------------------------------------------- audios sueltos

    /** Reproduce un audio abierto desde otra app (no se añade a la biblioteca). */
    fun playLoose(uri: Uri, title: String, mime: String) {
        val casting = castDevice != null
        val key = Store.addLoose(uri, title, mime) {
            val ref = NowRef(Source.LOOSE, uri.toString())
            val p = inner
            // Al altavoz se le da todo de una vez; en el móvil ya suena y solo se completan los datos.
            if (casting) play(ref.source, ref.key)
            else if (p != null && now == ref && castDevice == null) mediaItem(ref)?.let { p.replaceMediaItem(p.currentMediaItemIndex, it) }
        }
        if (!casting) play(Source.LOOSE, key)
    }
}

/**
 * El reproductor que ven el sistema, la notificación, los auriculares y el reloj. Delega en el de
 * Media3 (que cambia solo entre el móvil y el altavoz), pero "siguiente", "anterior", aleatorio y
 * repetir los decide Kachiri.
 */
class KachiriPlayer(val inner: Player) : ForwardingSimpleBasePlayer(inner) {
    fun refresh() = invalidateState()

    override fun getState(): State {
        val s = super.getState()
        val cmds = s.availableCommands.buildUpon()
        if (Playback.now != null) {
            cmds.addAll(
                COMMAND_SEEK_TO_NEXT, COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
                COMMAND_SEEK_TO_PREVIOUS, COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
            )
        }
        cmds.addAll(COMMAND_SET_SHUFFLE_MODE, COMMAND_SET_REPEAT_MODE)
        return s.buildUpon()
            .setAvailableCommands(cmds.build())
            .setShuffleModeEnabled(Store.shuffle)
            .setRepeatMode(
                when (Store.repeat) {
                    Repeat.OFF -> REPEAT_MODE_OFF
                    Repeat.ALL -> REPEAT_MODE_ALL
                    Repeat.ONE -> REPEAT_MODE_ONE
                },
            )
            .build()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        when (seekCommand) {
            COMMAND_SEEK_TO_NEXT, COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> Playback.next()
            COMMAND_SEEK_TO_PREVIOUS, COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> Playback.prev()
            else -> return super.handleSeek(mediaItemIndex, positionMs, seekCommand)
        }
        return Futures.immediateVoidFuture()
    }

    override fun handleSetShuffleModeEnabled(shuffleModeEnabled: Boolean): ListenableFuture<*> {
        Playback.setShuffle(shuffleModeEnabled)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetRepeatMode(repeatMode: Int): ListenableFuture<*> {
        Playback.setRepeat(
            when (repeatMode) {
                REPEAT_MODE_ONE -> Repeat.ONE
                REPEAT_MODE_ALL -> Repeat.ALL
                else -> Repeat.OFF
            },
        )
        return Futures.immediateVoidFuture()
    }

    override fun handleSetMediaItems(mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<*> {
        Playback.playFromController(mediaItems, startIndex, startPositionMs)
        return Futures.immediateVoidFuture()
    }
}
