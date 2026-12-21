@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.dusthandler.kachiri

import android.app.Application
import android.app.PendingIntent
import android.content.Intent
import androidx.media3.cast.Cast
import androidx.media3.cast.CastParams
import androidx.media3.cast.CastPlayer
import com.google.android.gms.cast.CastMediaControlIntent
import androidx.media3.cast.RemoteCastPlayer
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSession.MediaItemsWithStartPosition
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

class KachiriApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Store.init(this)
        // Google Cast: receptor por defecto de Google (muestra título y carátula en el Nest Hub),
        // y que se pueda volver del altavoz al móvil desde el selector de salida del sistema.
        runCatching {
            Cast.getSingletonInstance(this).initialize(
                CastParams.Builder()
                    .setReceiverApplicationId(CastMediaControlIntent.DEFAULT_MEDIA_RECEIVER_APPLICATION_ID)
                    .setRemoteToLocalEnabled(true)
                    .build(),
            )
        }
    }
}

/**
 * Servicio de reproducción: mantiene la música sonando con la app cerrada, y la publica al sistema
 * (notificación, pantalla de bloqueo, auriculares, reloj, Android Auto).
 */
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null

    override fun onCreate() {
        super.onCreate()
        Store.init(this)
        val local = ExoPlayer.Builder(this)
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                /* handleAudioFocus = */ true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_LOCAL)
            .build()
        val remote = RemoteCastPlayer.Builder(this).setMediaItemConverter(CastConverter()).build()
        val cast = CastPlayer.Builder(this).setLocalPlayer(local).setRemotePlayer(remote).build()
        cast.addListener(object : Player.Listener {
            override fun onDeviceInfoChanged(deviceInfo: DeviceInfo) {
                if (deviceInfo.playbackType != DeviceInfo.PLAYBACK_TYPE_REMOTE) CastServer.stopLater()
            }
        })
        val player = KachiriPlayer(cast)
        Playback.attach(player)
        val open = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(open)
            .setBitmapLoader(CacheBitmapLoader(ArtBitmapLoader()))
            .setCallback(Callback)
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        Playback.saveResume()
        val p = session?.player
        if (p == null || !p.playWhenReady || p.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        Playback.detach()
        CastServer.keepAwake(false)
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }

    private object Callback : MediaSession.Callback {
        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> {
            val resolved = mediaItems.mapNotNull { m -> NowRef.parse(m.mediaId)?.let { Playback.mediaItem(it) } }.toMutableList()
            return Futures.immediateFuture(resolved)
        }

        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            isForPlayback: Boolean,
        ): ListenableFuture<MediaItemsWithStartPosition> {
            val (item, pos) = Playback.resumptionItem()
                ?: return Futures.immediateFailedFuture(UnsupportedOperationException())
            return Futures.immediateFuture(MediaItemsWithStartPosition(listOf(item), 0, pos))
        }
    }
}
