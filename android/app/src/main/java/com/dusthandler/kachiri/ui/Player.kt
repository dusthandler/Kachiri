package com.dusthandler.kachiri.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.dusthandler.kachiri.Playback
import com.dusthandler.kachiri.R
import com.dusthandler.kachiri.Repeat
import com.dusthandler.kachiri.Store

/** Pantalla grande de lo que suena. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PlayerScreen(onClose: () -> Unit) {
    val t = Playback.now?.let { Store.rev; Playback.currentTrack() }
    Column(
        Modifier.fillMaxSize().background(K.bg).windowInsetsPadding(WindowInsets.statusBars).windowInsetsPadding(WindowInsets.navigationBars),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onClose) { Icon(KIcons.Down, stringResource(R.string.close), tint = K.text) }
            Spacer(Modifier.weight(1f))
            if (Store.mix.isNotEmpty()) Text(stringResource(R.string.mix_count, Store.mixQueue().size), color = K.accent, fontSize = 11.sp, letterSpacing = 1.sp)
            Spacer(Modifier.weight(1f))
            CastButton()
        }
        if (t == null) {
            Spacer(Modifier.weight(1f))
            Text(stringResource(R.string.nothing_playing), color = K.dim)
            Spacer(Modifier.weight(1f))
            return@Column
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 32.dp, vertical = 12.dp), contentAlignment = Alignment.Center) {
            val side = minOf(maxWidth, maxHeight)
            ArtImage(t, side, 14.dp, 1024)
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 28.dp)) {
            Text(t.title, color = K.text, fontSize = 21.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val sub = listOf(t.artist, t.album).filter { it.isNotEmpty() }.joinToString(" · ")
            if (sub.isNotEmpty()) Text(sub, color = K.dim, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(14.dp))
            Store.rev
            Stars(Store.stars(t.key), size = 26.dp, gap = 9.dp, onRate = { Store.setStars(t, it); Playback.queueChanged() })
            Spacer(Modifier.height(10.dp))
            SeekBar(t.durMs)
        }
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = { Playback.setShuffle(!Store.shuffle) }) {
                Icon(KIcons.Shuffle, stringResource(R.string.shuffle), tint = if (Store.shuffle) K.accent else K.faint)
            }
            IconButton(onClick = { Playback.prev() }, Modifier.size(56.dp)) { Icon(KIcons.Prev, stringResource(R.string.previous), Modifier.size(34.dp), tint = K.text) }
            Box(
                Modifier.size(72.dp).clip(CircleShape).background(K.text),
                contentAlignment = Alignment.Center,
            ) {
                IconButton(onClick = { Playback.toggle() }, Modifier.size(72.dp)) {
                    Icon(if (Playback.isPlaying) KIcons.Pause else KIcons.Play, stringResource(if (Playback.isPlaying) R.string.pause else R.string.play), Modifier.size(38.dp), tint = K.bar)
                }
            }
            IconButton(onClick = { Playback.next() }, Modifier.size(56.dp)) { Icon(KIcons.Next, stringResource(R.string.next), Modifier.size(34.dp), tint = K.text) }
            IconButton(onClick = { Playback.cycleRepeat() }) {
                val r = Store.repeat
                Icon(
                    if (r == Repeat.ONE) KIcons.RepeatOne else KIcons.Repeat,
                    stringResource(when (r) { Repeat.OFF -> R.string.repeat_off; Repeat.ALL -> R.string.repeat_all; Repeat.ONE -> R.string.repeat_one }),
                    tint = if (r == Repeat.OFF) K.faint else K.accent,
                )
            }
        }
        val dev = Playback.castDevice
        if (dev != null) CastVolume(dev) else Spacer(Modifier.height(24.dp))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SeekBar(trackDur: Long) {
    var dragging by remember { mutableStateOf<Float?>(null) }
    val pos by produceState(0L to trackDur) {
        while (true) {
            val p = Playback.player
            value = (p?.currentPosition ?: 0L) to (p?.duration?.takeIf { it > 0 } ?: trackDur)
            kotlinx.coroutines.delay(if (Playback.isPlaying) 200 else 700)
        }
    }
    val (cur, dur) = pos
    val frac = dragging ?: if (dur > 0) (cur.toFloat() / dur).coerceIn(0f, 1f) else 0f
    Slider(
        value = frac,
        onValueChange = { dragging = it },
        onValueChangeFinished = { dragging?.let { Playback.seekTo((it * dur).toLong()) }; dragging = null },
        colors = SliderDefaults.colors(thumbColor = K.text, activeTrackColor = K.accent, inactiveTrackColor = K.line),
        modifier = Modifier.fillMaxWidth(),
    )
    Row(Modifier.fillMaxWidth()) {
        Text(fmtTime(if (dragging != null) (frac * dur).toLong() else cur), color = K.faint, fontSize = 12.sp)
        Spacer(Modifier.weight(1f))
        Text(fmtTime(dur), color = K.faint, fontSize = 12.sp, textAlign = TextAlign.End)
    }
}

@Composable
private fun CastVolume(device: String) {
    var drag by remember { mutableStateOf<Float?>(null) }
    val vol by produceState(0 to 20) {
        while (true) {
            val p = Playback.player
            value = (p?.deviceVolume ?: 0) to (p?.deviceInfo?.maxVolume?.takeIf { it > 0 } ?: 20)
            kotlinx.coroutines.delay(500)
        }
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 28.dp, vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(KIcons.Speaker, null, Modifier.size(18.dp), tint = K.accent)
            Spacer(Modifier.width(8.dp))
            Text(stringResource(R.string.playing_on, device.ifEmpty { stringResource(R.string.speaker) }), color = K.accent, fontSize = 13.sp)
        }
        val (v, max) = vol
        Slider(
            value = drag ?: (v.toFloat() / max),
            onValueChange = { drag = it; Playback.player?.setDeviceVolume((it * max).toInt(), 0) },
            onValueChangeFinished = { drag = null },
            colors = SliderDefaults.colors(thumbColor = K.text, activeTrackColor = K.dim, inactiveTrackColor = K.line),
        )
    }
}
