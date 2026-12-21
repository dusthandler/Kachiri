package com.dusthandler.kachiri.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.dusthandler.kachiri.Playback
import com.dusthandler.kachiri.R
import kotlinx.coroutines.delay
import kotlin.math.roundToInt
import kotlin.math.cos
import kotlin.math.sin

/** Colores de Kachiri: los mismos grises neutros y el mismo naranja que en el PC. */
object K {
    val bg = Color(0xFF171717)
    val side = Color(0xFF111111)
    val bar = Color(0xFF0E0E0E)
    val hover = Color(0xFF222222)
    val selected = Color(0xFF2D2D2D)
    val line = Color(0xFF282828)
    val text = Color(0xFFEDEDED)
    val dim = Color(0xFF9F9F9F)
    val faint = Color(0xFF676767)
    val accent = Color(0xFFF2A54A)
    val danger = Color(0xFFE56B6B)
    val starOn = Color(0xFFD9D9D9)
    val starOff = Color(0xFF3B3B3B)
    val chip = Color(0xFF2E2E2E)
    val field = Color(0xFF0D0D0D)
    val panel = Color(0xFF1E1E1E)
}

@Composable
fun KachiriTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = K.accent,
            onPrimary = Color(0xFF141414),
            secondary = K.accent,
            background = K.bg,
            onBackground = K.text,
            surface = K.panel,
            onSurface = K.text,
            surfaceVariant = K.selected,
            onSurfaceVariant = K.dim,
            surfaceContainer = K.panel,
            surfaceContainerHigh = Color(0xFF252525),
            surfaceContainerHighest = Color(0xFF2B2B2B),
            surfaceContainerLow = K.side,
            outline = Color(0xFF444444),
            outlineVariant = K.line,
            error = K.danger,
        ),
        content = content,
    )
}

/** Contorno de una estrella de puntas redondeadas, como las del PC. */
private fun starPath(c: Offset, r: Float): Path {
    val corners = (0 until 10).map { i ->
        val a = Math.toRadians(-90.0 + 36.0 * i)
        val rr = if (i % 2 == 0) r else r * 0.52f
        Offset(c.x + cos(a).toFloat() * rr, c.y + sin(a).toFloat() * rr)
    }
    val p = Path()
    for (i in 0 until 10) {
        val prev = corners[(i + 9) % 10]
        val cur = corners[i]
        val next = corners[(i + 1) % 10]
        val k = if (i % 2 == 0) 0.46f else 0.22f
        val a = cur + (prev - cur) * k
        val b = cur + (next - cur) * k
        if (i == 0) p.moveTo(a.x, a.y) else p.lineTo(a.x, a.y)
        p.quadraticTo(cur.x, cur.y, b.x, b.y)
    }
    p.close()
    return p
}

/**
 * Cinco estrellas. Si hay `onRate`, se pueden tocar: tocar la que ya está puesta las quita.
 */
@Composable
fun Stars(
    n: Int,
    modifier: Modifier = Modifier,
    size: Dp = 12.dp,
    gap: Dp = 2.dp,
    on: Color = K.starOn,
    off: Color? = K.starOff,
    onRate: ((Int) -> Unit)? = null,
) {
    val touch = if (onRate != null) Modifier.pointerInput(n) {
        detectTapGestures { pos ->
            val step = (size + gap).toPx()
            val i = (pos.x / step).toInt().coerceIn(0, 4) + 1
            onRate(if (i == n) 0 else i)
        }
    } else Modifier
    // Para quien usa la app con TalkBack: cuántas hay y, si se pueden cambiar, subir y bajar.
    val label = if (n == 0) stringResource(R.string.unrated) else pluralStringResource(R.plurals.stars, n, n)
    val title = stringResource(R.string.rating)
    val spoken = if (onRate == null) Modifier.semantics { contentDescription = label } else Modifier.semantics {
        contentDescription = title
        stateDescription = label
        progressBarRangeInfo = ProgressBarRangeInfo(n.toFloat(), 0f..5f, 4)
        setProgress { v -> val i = v.roundToInt().coerceIn(0, 5); if (i == n) false else { onRate(i); true } }
    }
    Canvas(modifier.then(touch).then(spoken).width(size * 5 + gap * 4).height(size)) {
        val step = (size + gap).toPx()
        val r = size.toPx() / 2f
        for (i in 0 until 5) {
            val c = Offset(r + step * i, r + r * 0.06f)
            val fill = if (i < n) on else off ?: continue
            drawPath(starPath(c, r), fill)
        }
    }
}

/** Una sola estrella (para botones). */
@Composable
fun OneStar(size: Dp, color: Color, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size)) {
        val r = this.size.minDimension / 2f
        drawPath(starPath(Offset(r, r + r * 0.06f), r), color)
    }
}

/** El puntito LED de las listas: encendido = la lista entra en la mezcla. */
@Composable
fun Led(on: Boolean, name: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val label = stringResource(R.string.in_the_mix, name)
    Box(
        modifier
            .size(40.dp)
            .toggleable(on, remember { MutableInteractionSource() }, indication = null, role = Role.Switch, onValueChange = { onClick() })
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(20.dp)) {
            val c = center
            if (on) {
                drawCircle(K.accent.copy(alpha = 0.16f), radius = 9.dp.toPx(), center = c)
                drawCircle(K.accent.copy(alpha = 0.35f), radius = 6.dp.toPx(), center = c)
                drawCircle(K.accent, radius = 4.3.dp.toPx(), center = c)
                drawCircle(Color(0xFFFFE2B8), radius = 1.3.dp.toPx(), center = c + Offset(-1.2.dp.toPx(), -1.2.dp.toPx()))
            } else {
                drawCircle(Color(0xFF3A3A3A), radius = 4.3.dp.toPx(), center = c)
            }
        }
    }
}

/** Etiqueta de filtro con su × para quitarla. */
@Composable
fun FilterChip(text: String, icon: androidx.compose.ui.graphics.vector.ImageVector? = null, stars: Int = 0, onRemove: () -> Unit) {
    Row(
        Modifier
            .clip(RoundedCornerShape(14.dp))
            .background(K.chip)
            .border(1.dp, K.accent.copy(alpha = 0.5f), RoundedCornerShape(14.dp))
            .clickable(onClickLabel = stringResource(R.string.remove_filter), onClick = onRemove)
            .padding(start = 10.dp, end = 6.dp)
            .height(28.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        if (icon != null) Icon(icon, null, Modifier.size(14.dp), tint = K.dim)
        if (stars > 0) Stars(stars, size = 11.dp, off = null)
        Text(text, color = K.text, fontSize = 13.sp, maxLines = 1)
        Spacer(Modifier.width(2.dp))
        Icon(KIcons.Close, null, Modifier.size(14.dp), tint = K.dim)
    }
}

/** En horizontal, lo que ocupan la cámara y los botones de navegación a los lados. */
val sideInsets: WindowInsets
    @Composable get() = WindowInsets.systemBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal)

/**
 * Por dónde va lo que suena y cuánto dura. Solo está pendiente con la app a la vista y la música en
 * marcha; en pausa se mira una vez, cuando algo cambia.
 */
@Composable
fun rememberPosition(everyMs: Long): Pair<Long, Long> {
    val owner = LocalLifecycleOwner.current
    val playing = Playback.isPlaying
    val pos by produceState(0L to 0L, playing, Playback.now, Playback.moved, Playback.ready) {
        owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            do {
                val p = Playback.player
                val dur = p?.duration?.takeIf { it > 0 } ?: (Playback.currentTrack()?.durMs ?: 0)
                value = (p?.currentPosition ?: 0) to dur
                delay(everyMs)
            } while (playing)
        }
    }
    return pos
}

fun fmtTime(ms: Long): String {
    if (ms <= 0) return "0:00"
    val s = (ms + 500) / 1000 // redondeando, como en el PC
    val h = s / 3600
    val m = (s % 3600) / 60
    val sec = s % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, sec) else "%d:%02d".format(m, sec)
}

fun fmtTotal(ms: Long): String {
    val min = (ms + 30_000) / 60_000
    val h = min / 60
    return if (h > 0) "$h h ${min % 60} min" else "$min min"
}

@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    Text(text, color = K.faint, fontSize = 11.sp, letterSpacing = 1.2.sp, modifier = modifier)
}

@Composable
fun KText(text: String, modifier: Modifier = Modifier, color: Color = K.text, size: Int = 15) {
    Text(text, modifier, color = color, fontSize = size.sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
}

@Composable
fun DimText(text: String, modifier: Modifier = Modifier) = KText(text, modifier, K.dim, 13)

@Composable
fun Typo() = MaterialTheme.typography
