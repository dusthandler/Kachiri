package com.dusthandler.kachiri.ui

import android.graphics.Bitmap
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.dusthandler.kachiri.Art
import com.dusthandler.kachiri.Entry
import com.dusthandler.kachiri.FilterTag
import com.dusthandler.kachiri.LibSort
import com.dusthandler.kachiri.Playback
import com.dusthandler.kachiri.Playlist
import com.dusthandler.kachiri.R
import com.dusthandler.kachiri.Source
import com.dusthandler.kachiri.StarFilter
import com.dusthandler.kachiri.Store
import com.dusthandler.kachiri.TagField
import com.dusthandler.kachiri.Track
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Una fila de la lista que se ve: la canción (si está en el móvil) y, en playlists, su entrada. */
data class Row(val track: Track?, val entry: Entry?, val index: Int) {
    val key: String get() = track?.key ?: entry!!.key
    val title: String get() = track?.title ?: entry?.title?.ifEmpty { null } ?: key.substringAfterLast('/').substringBeforeLast('.')
    val artist: String get() = track?.artist ?: entry?.artist ?: ""
    val album: String get() = track?.album ?: entry?.album ?: ""
    val durMs: Long get() = track?.durMs ?: entry?.durSec?.let { (it * 1000).toLong() } ?: 0
}

sealed class Dlg {
    data class AddTo(val tracks: List<Track>) : Dlg()
    data class NewPlaylist(val then: List<Track>) : Dlg()
    data class Rename(val p: Playlist) : Dlg()
    data class Delete(val p: Playlist) : Dlg()
    data object Folders : Dlg()
    data object Sync : Dlg()
    data object About : Dlg()
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainScreen(onAskPermission: () -> Unit) {
    if (!Store.hasPermission) {
        PermissionScreen(onAskPermission)
        return
    }
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    var playerOpen by rememberSaveable { mutableStateOf(false) }
    var sheet by remember { mutableStateOf<Row?>(null) }
    var dlg by remember { mutableStateOf<Dlg?>(null) }
    val snack = remember { SnackbarHostState() }

    LaunchedEffect(Store.message) {
        val m = Store.message ?: return@LaunchedEffect
        Store.message = null
        snack.showSnackbar(m)
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(K.bg)) {
        // En una pantalla grande las listas están siempre a la vista, a la izquierda, como en el PC.
        val wide = maxWidth >= 840.dp && maxHeight >= 480.dp
        // Con el reproductor encima, TalkBack no debe leer la lista que queda tapada.
        val covered = if (playerOpen) Modifier.clearAndSetSemantics {} else Modifier
        val songs: @Composable (Modifier) -> Unit = { mod ->
            Column(mod) {
                Column(Modifier.background(K.bar).windowInsetsPadding(WindowInsets.statusBars).windowInsetsPadding(sideInsets)) {
                    TopBar(onMenu = if (wide) null else ({ scope.launch { drawer.open() } }), onDialog = { dlg = it })
                    if (Store.view == Source.LIBRARY) SearchArea()
                }
                Box(Modifier.weight(1f).windowInsetsPadding(sideInsets)) {
                    TrackList(onMenu = { sheet = it }, onDialog = { dlg = it })
                    SnackbarHost(snack, Modifier.align(Alignment.BottomCenter))
                }
            }
        }
        if (wide) {
            Column(Modifier.fillMaxSize().then(covered)) {
                Row(Modifier.weight(1f)) {
                    Box(Modifier.background(K.side).windowInsetsPadding(sideInsets.only(WindowInsetsSides.Start)).width(300.dp).fillMaxHeight()) {
                        SourcesPanel(onPick = { Store.setViewTo(it) }, onDialog = { dlg = it })
                    }
                    songs(Modifier.weight(1f).consumeWindowInsets(sideInsets.only(WindowInsetsSides.Start)))
                }
                MiniPlayer(onOpen = { playerOpen = true })
            }
        } else {
            ModalNavigationDrawer(
                drawerState = drawer,
                modifier = covered,
                drawerContent = {
                    ModalDrawerSheet(drawerContainerColor = K.side, drawerShape = RoundedCornerShape(topEnd = 16.dp, bottomEnd = 16.dp)) {
                        SourcesPanel(
                            onPick = { Store.setViewTo(it); scope.launch { drawer.close() } },
                            onDialog = { dlg = it },
                        )
                    }
                },
            ) {
                Column(Modifier.fillMaxSize()) {
                    songs(Modifier.weight(1f))
                    MiniPlayer(onOpen = { playerOpen = true })
                }
            }
        }
        BackHandler(!wide && drawer.isOpen) { scope.launch { drawer.close() } }
        BackHandler(playerOpen) { playerOpen = false }
        AnimatedVisibility(playerOpen, enter = slideInVertically { it }, exit = slideOutVertically { it }) {
            PlayerScreen(onClose = { playerOpen = false })
        }
    }
    sheet?.let { r -> TrackSheet(r, onDismiss = { sheet = null }, onDialog = { dlg = it }) }
    dlg?.let { d -> Dialogs(d, onDone = { dlg = it }) }
}

// --------------------------------------------------------------------------- barra superior

@Composable
private fun TopBar(onMenu: (() -> Unit)?, onDialog: (Dlg) -> Unit) {
    var menu by remember { mutableStateOf(false) }
    val view = Store.view
    val title = when (view) {
        Source.LIBRARY -> stringResource(R.string.all_music)
        Source.LOOSE -> stringResource(R.string.loose)
        else -> view
    }
    Row(Modifier.fillMaxWidth().height(56.dp).padding(start = 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        if (onMenu != null) IconButton(onClick = onMenu) { Icon(KIcons.Menu, stringResource(R.string.lists), tint = K.text) }
        else Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            KText(title, size = 18)
            val mix = Store.mix
            if (mix.isNotEmpty()) {
                val n by remember { derivedStateOf { Store.rev; Store.mixQueue().size } }
                Text(stringResource(R.string.mix_count, n), color = K.accent, fontSize = 11.sp, letterSpacing = 1.sp)
            }
        }
        CastButton()
        Box {
            IconButton(onClick = { menu = true }) { Icon(KIcons.More, stringResource(R.string.more), tint = K.text) }
            DropdownMenu(menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.shuffle_this)) },
                    leadingIcon = { Icon(KIcons.Shuffle, null) },
                    onClick = { menu = false; Playback.setShuffle(true); Playback.playList(view) },
                )
                if (view == Source.LIBRARY) {
                    HorizontalDivider()
                    for ((s, label) in listOf(
                        LibSort.FOLDER to R.string.sort_folder, LibSort.TITLE to R.string.sort_title,
                        LibSort.ARTIST to R.string.sort_artist, LibSort.ALBUM to R.string.sort_album,
                        LibSort.DURATION to R.string.sort_length, LibSort.RATING to R.string.sort_rating,
                    )) {
                        val on = Store.sort == s
                        DropdownMenuItem(
                            text = { Text(stringResource(label) + if (on) (if (Store.sortDesc) "  ↓" else "  ↑") else "", color = if (on) K.accent else K.text) },
                            leadingIcon = { Icon(KIcons.Sort, null, tint = if (on) K.accent else K.faint) },
                            onClick = { Store.changeSort(s); Playback.queueChanged() },
                        )
                    }
                }
                HorizontalDivider()
                DropdownMenuItem(text = { Text(stringResource(R.string.music_folders)) }, leadingIcon = { Icon(KIcons.Folder, null) }, onClick = { menu = false; onDialog(Dlg.Folders) })
                DropdownMenuItem(text = { Text(stringResource(R.string.sync_with_pc)) }, leadingIcon = { Icon(KIcons.Sync, null) }, onClick = { menu = false; onDialog(Dlg.Sync) })
                DropdownMenuItem(text = { Text(stringResource(R.string.about)) }, leadingIcon = { Icon(KIcons.Info, null) }, onClick = { menu = false; onDialog(Dlg.About) })
            }
        }
    }
}

// --------------------------------------------------------------------------- buscador

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SearchArea() {
    val focus = LocalFocusManager.current
    var starMenu by remember { mutableStateOf(false) }
    Column(Modifier.padding(start = 12.dp, end = 4.dp, bottom = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).height(42.dp).clip(RoundedCornerShape(21.dp)).background(K.field).border(1.dp, K.line, RoundedCornerShape(21.dp)).padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(KIcons.Search, null, Modifier.size(18.dp), tint = K.faint)
                Spacer(Modifier.width(10.dp))
                Box(Modifier.weight(1f)) {
                    if (Store.liveFilter.isEmpty()) {
                        KText(stringResource(if (Store.tags.isEmpty()) R.string.search_hint else R.string.search_more), color = K.faint, size = 14)
                    }
                    BasicTextField(
                        value = Store.liveFilter,
                        onValueChange = { Store.liveFilter = it; Playback.queueChanged() },
                        singleLine = true,
                        textStyle = LocalTextStyle.current.copy(color = K.text, fontSize = 14.sp),
                        cursorBrush = SolidColor(K.accent),
                        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = {
                            // Enter fija la búsqueda como etiqueta y deja el buscador libre para sumar otra.
                            if (Store.liveFilter.isNotBlank()) {
                                Store.addTag(FilterTag(TagField.ANY, Store.liveFilter.trim()))
                                Store.liveFilter = ""
                                Playback.queueChanged()
                            } else focus.clearFocus()
                        }),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (Store.liveFilter.isNotEmpty()) {
                    Icon(KIcons.Close, stringResource(R.string.clear), Modifier.size(20.dp).clickable { Store.liveFilter = ""; Playback.queueChanged() }, tint = K.dim)
                }
            }
            Box {
                val active = Store.starFilter != StarFilter.Any
                val label = stringResource(R.string.filter_stars)
                IconButton(onClick = { starMenu = true }, Modifier.semantics { contentDescription = label }) {
                    OneStar(18.dp, if (active) K.accent else K.dim)
                }
                StarFilterMenu(starMenu) { starMenu = false }
            }
        }
        val tags = Store.tags
        val sf = Store.starFilter
        if (tags.isNotEmpty() || sf != StarFilter.Any) {
            FlowRow(Modifier.padding(top = 8.dp, end = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (t in tags) {
                    FilterChip(
                        t.text,
                        icon = when (t.field) { TagField.ARTIST -> KIcons.Person; TagField.ALBUM -> KIcons.Album; else -> null },
                        onRemove = { Store.removeTag(t); Playback.queueChanged() },
                    )
                }
                when (sf) {
                    StarFilter.Any -> {}
                    StarFilter.Unrated -> FilterChip(stringResource(R.string.unrated), onRemove = { Store.changeStarFilter(StarFilter.Any); Playback.queueChanged() })
                    is StarFilter.Exactly -> FilterChip(stringResource(R.string.exactly), stars = sf.n, onRemove = { Store.changeStarFilter(StarFilter.Any); Playback.queueChanged() })
                    is StarFilter.AtLeast -> FilterChip(stringResource(R.string.or_more), stars = sf.n, onRemove = { Store.changeStarFilter(StarFilter.Any); Playback.queueChanged() })
                }
            }
        }
    }
}

@Composable
private fun StarFilterMenu(open: Boolean, onClose: () -> Unit) {
    DropdownMenu(open, onDismissRequest = onClose) {
        fun pick(f: StarFilter) { Store.changeStarFilter(f); Playback.queueChanged(); onClose() }
        val cur = Store.starFilter
        DropdownMenuItem(text = { Text(stringResource(R.string.all_songs), color = if (cur == StarFilter.Any) K.accent else K.text) }, onClick = { pick(StarFilter.Any) })
        DropdownMenuItem(text = { Text(stringResource(R.string.unrated), color = if (cur == StarFilter.Unrated) K.accent else K.text) }, onClick = { pick(StarFilter.Unrated) })
        HorizontalDivider()
        for (n in 5 downTo 1) {
            val f = StarFilter.AtLeast(n)
            DropdownMenuItem(
                text = { Row(verticalAlignment = Alignment.CenterVertically) { Stars(n, size = 13.dp, off = K.starOff); Spacer(Modifier.width(10.dp)); Text(stringResource(if (n == 5) R.string.exactly else R.string.or_more), color = if (cur == f || (n == 5 && cur == StarFilter.Exactly(5))) K.accent else K.dim) } },
                onClick = { pick(if (n == 5) StarFilter.Exactly(5) else f) },
            )
        }
        HorizontalDivider()
        for (n in 4 downTo 1) {
            val f = StarFilter.Exactly(n)
            DropdownMenuItem(
                text = { Row(verticalAlignment = Alignment.CenterVertically) { Stars(n, size = 13.dp, off = K.starOff); Spacer(Modifier.width(10.dp)); Text(stringResource(R.string.exactly), color = if (cur == f) K.accent else K.dim) } },
                onClick = { pick(f) },
            )
        }
    }
}

// --------------------------------------------------------------------------- lista

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun TrackList(onMenu: (Row) -> Unit, onDialog: (Dlg) -> Unit) {
    val view = Store.view
    val rows by remember {
        derivedStateOf {
            Store.rev
            when (val v = Store.view) {
                Source.LIBRARY -> Store.libraryRows().mapIndexed { i, t -> Row(t, null, i) }
                Source.LOOSE -> Store.loose.values.mapIndexed { i, t -> Row(t, null, i) }
                else -> Store.playlist(v)?.entries?.mapIndexed { i, e -> Row(Store.byKey[e.key], e, i) } ?: emptyList()
            }
        }
    }
    val state = rememberLazyListState()
    val now = Playback.now
    // Al pasar de canción a mano, centrarla en la lista (si es de la lista que se ve).
    LaunchedEffect(Playback.jump, now?.key) {
        if (Playback.jump == 0 || now == null) return@LaunchedEffect
        val i = rows.indexOfFirst { it.key == now.key }
        if (i < 0) return@LaunchedEffect
        val visible = state.layoutInfo.visibleItemsInfo
        val shown = visible.size.coerceAtLeast(1)
        if (visible.none { it.index == i } || visible.firstOrNull()?.index == i || visible.lastOrNull()?.index == i) {
            state.animateScrollToItem((i - shown / 2).coerceAtLeast(0))
        }
    }
    if (rows.isEmpty()) {
        EmptyList(view, onDialog)
        return
    }
    Column {
        val total = rows.sumOf { it.durMs }
        Text(
            pluralStringResource(R.plurals.songs, rows.size, rows.size) + " · " + fmtTotal(total),
            color = K.faint, fontSize = 12.sp, modifier = Modifier.padding(start = 16.dp, top = 6.dp, bottom = 4.dp),
        )
        LazyColumn(state = state, modifier = Modifier.fillMaxSize()) {
            itemsIndexed(rows, key = { i, r -> "$i:${r.key}" }) { _, r ->
                TrackRow(r, playing = now != null && now.key == r.key, onMenu = onMenu)
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun TrackRow(r: Row, playing: Boolean, onMenu: (Row) -> Unit) {
    val missing = r.track == null
    val more = stringResource(R.string.more)
    val stars = if (r.track != null) { Store.rev; Store.stars(r.key) } else 0
    Row(
        Modifier
            .fillMaxWidth()
            .background(if (playing) K.selected else K.bg)
            .combinedClickable(
                onClick = { if (!missing) Playback.play(Store.view, r.key) else Store.message = Store.app.getString(R.string.not_on_phone) },
                onLongClick = { onMenu(r) },
                onLongClickLabel = more,
            )
            .padding(start = 16.dp, end = 12.dp, top = 9.dp, bottom = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            KText(r.title, color = when { missing -> K.faint; playing -> K.accent; else -> K.text }, size = 15)
            val sub = listOf(r.artist, r.album).filter { it.isNotEmpty() }.joinToString(" · ")
            if (sub.isNotEmpty()) KText(sub, color = if (missing) K.faint else K.dim, size = 13)
        }
        Spacer(Modifier.width(10.dp))
        Column(horizontalAlignment = Alignment.End) {
            if (stars > 0) Stars(stars, size = 10.dp, off = null)
            Text(fmtTime(r.durMs), color = K.faint, fontSize = 12.sp)
        }
    }
}

@Composable
private fun EmptyList(view: String, onDialog: (Dlg) -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        when {
            !Store.loaded -> Text(stringResource(R.string.loading), color = K.dim)
            view == Source.LIBRARY && Store.library.isEmpty() -> {
                Icon(KIcons.Music, null, Modifier.size(48.dp), tint = K.faint)
                Spacer(Modifier.height(16.dp))
                Text(stringResource(R.string.no_music_title), color = K.text, fontSize = 18.sp)
                Spacer(Modifier.height(8.dp))
                Text(stringResource(R.string.no_music_body), color = K.dim, fontSize = 14.sp)
                Spacer(Modifier.height(20.dp))
                Text(stringResource(R.string.sync_with_pc), color = K.accent, modifier = Modifier.clickable { onDialog(Dlg.Sync) }.padding(8.dp))
                Text(stringResource(R.string.music_folders), color = K.accent, modifier = Modifier.clickable { onDialog(Dlg.Folders) }.padding(8.dp))
            }
            view == Source.LIBRARY -> Text(stringResource(R.string.no_match), color = K.dim)
            else -> Text(stringResource(R.string.empty_playlist_hint), color = K.dim)
        }
    }
}

// --------------------------------------------------------------------------- mini reproductor

@Composable
fun ArtImage(t: Track?, size: androidx.compose.ui.unit.Dp, corner: androidx.compose.ui.unit.Dp, px: Int) {
    val bmp by produceState<Bitmap?>(t?.let { Art.cached(it, px) }, t?.id) {
        value = t?.let { withContext(Dispatchers.IO) { Art.load(it, px) } }
    }
    Box(Modifier.size(size).clip(RoundedCornerShape(corner)).background(K.selected), contentAlignment = Alignment.Center) {
        val b = bmp
        if (b != null) Image(b.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        else Icon(KIcons.Music, null, Modifier.size(size * 0.4f), tint = K.faint)
    }
}

@Composable
private fun MiniPlayer(onOpen: () -> Unit) {
    val t = Playback.now?.let { Store.rev; Playback.currentTrack() }
    Column(Modifier.background(K.bar).windowInsetsPadding(WindowInsets.navigationBars).windowInsetsPadding(sideInsets)) {
        if (t == null) return@Column
        val (pos, dur) = rememberPosition(500)
        Box(Modifier.fillMaxWidth().height(2.dp).background(K.line)) {
            val f = if (dur > 0) (pos.toFloat() / dur).coerceIn(0f, 1f) else 0f
            Box(Modifier.fillMaxWidth(f).height(2.dp).background(K.accent))
        }
        Row(Modifier.fillMaxWidth().clickable(onClick = onOpen).padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            ArtImage(t, 44.dp, 6.dp, Art.SMALL)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                KText(t.title, size = 15)
                val dev = Playback.castDevice
                if (dev != null) KText(stringResource(R.string.playing_on, dev.ifEmpty { stringResource(R.string.speaker) }), color = K.accent, size = 12)
                else if (t.artist.isNotEmpty()) DimText(t.artist)
            }
            IconButton(onClick = { Playback.toggle() }) {
                Icon(if (Playback.isPlaying) KIcons.Pause else KIcons.Play, stringResource(if (Playback.isPlaying) R.string.pause else R.string.play), Modifier.size(30.dp), tint = K.text)
            }
            IconButton(onClick = { Playback.next() }) { Icon(KIcons.Next, stringResource(R.string.next), tint = K.text) }
        }
    }
}

// --------------------------------------------------------------------------- permiso

@Composable
private fun PermissionScreen(onAsk: () -> Unit) {
    Column(
        Modifier.fillMaxSize().background(K.bg).windowInsetsPadding(WindowInsets.statusBars).windowInsetsPadding(sideInsets).verticalScroll(rememberScrollState()).padding(32.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text("Kachiri", color = K.text, fontSize = 32.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(16.dp))
        Text(stringResource(R.string.permission_body), color = K.dim, fontSize = 16.sp)
        Spacer(Modifier.height(28.dp))
        Text(
            stringResource(R.string.permission_button),
            color = K.bar, fontSize = 16.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.clip(RoundedCornerShape(24.dp)).background(K.accent).clickable(onClick = onAsk).padding(horizontal = 24.dp, vertical = 12.dp),
        )
    }
}
