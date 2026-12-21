@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.dusthandler.kachiri.ui

import android.content.Intent
import android.net.Uri
import android.view.ContextThemeWrapper
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.cast.MediaRouteButtonFactory
import androidx.mediarouter.app.MediaRouteButton
import com.dusthandler.kachiri.BuildConfig
import com.dusthandler.kachiri.FilterTag
import com.dusthandler.kachiri.Playback
import com.dusthandler.kachiri.R
import com.dusthandler.kachiri.Source
import com.dusthandler.kachiri.Store
import com.dusthandler.kachiri.TagField
import com.dusthandler.kachiri.Track

// --------------------------------------------------------------------------- botón de emitir

/** El botón estándar de Google Cast (solo aparece si hay altavoces o pantallas en la red). */
@Composable
fun CastButton() {
    AndroidView(
        factory = { ctx ->
            MediaRouteButton(ContextThemeWrapper(ctx, R.style.Theme_Kachiri_Cast)).also {
                runCatching { MediaRouteButtonFactory.setUpMediaRouteButton(ctx, it) }
            }
        },
        modifier = Modifier.size(48.dp),
    )
}

// --------------------------------------------------------------------------- listas (cajón)

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SourcesPanel(onPick: (String) -> Unit, onDialog: (Dlg) -> Unit) {
    Column(Modifier.windowInsetsPadding(WindowInsets.statusBars).padding(vertical = 12.dp)) {
        Text("Kachiri", color = K.text, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(start = 20.dp, bottom = 16.dp))
        SectionLabel(stringResource(R.string.library_caps), Modifier.padding(start = 20.dp, bottom = 4.dp))
        Store.rev
        SourceRow(Source.LIBRARY, stringResource(R.string.all_music), Store.library.size, onPick)
        if (Store.loose.isNotEmpty()) SourceRow(Source.LOOSE, stringResource(R.string.loose), Store.loose.size, onPick, led = false)
        Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            SectionLabel(stringResource(R.string.playlists_caps), Modifier.weight(1f))
            IconButton(onClick = { onDialog(Dlg.NewPlaylist(emptyList())) }) { Icon(KIcons.Add, stringResource(R.string.new_playlist), tint = K.dim) }
        }
        if (Store.playlists.isEmpty()) {
            Text(stringResource(R.string.no_playlists), color = K.faint, fontSize = 13.sp, modifier = Modifier.padding(start = 20.dp, end = 20.dp, top = 4.dp))
        }
        LazyColumn(Modifier.weight(1f, fill = false)) {
            items(Store.playlists, key = { it.name }) { p ->
                var menu by remember { mutableStateOf(false) }
                Box {
                    SourceRow(p.name, p.name, p.entries.size, onPick, onLong = { menu = true })
                    DropdownMenu(menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(text = { Text(stringResource(R.string.rename)) }, leadingIcon = { Icon(KIcons.Edit, null) }, onClick = { menu = false; onDialog(Dlg.Rename(p)) })
                        DropdownMenuItem(text = { Text(stringResource(R.string.delete), color = K.danger) }, leadingIcon = { Icon(KIcons.Delete, null, tint = K.danger) }, onClick = { menu = false; onDialog(Dlg.Delete(p)) })
                    }
                }
            }
        }
        if (Store.mix.isNotEmpty()) {
            HorizontalDivider(Modifier.padding(vertical = 8.dp), color = K.line)
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.mix_count, Store.mixQueue().size), color = K.accent, fontSize = 12.sp, letterSpacing = 1.sp, modifier = Modifier.weight(1f))
                TextButton(onClick = { Store.clearMix(); Playback.queueChanged() }) { Text(stringResource(R.string.leds_off), color = K.dim) }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SourceRow(id: String, name: String, count: Int, onPick: (String) -> Unit, led: Boolean = true, onLong: (() -> Unit)? = null) {
    val sel = Store.view == id
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp)
            .background(if (sel) K.selected else K.side, androidx.compose.foundation.shape.RoundedCornerShape(10.dp))
            .combinedClickable(onClick = { onPick(id) }, onLongClick = onLong)
            .padding(end = 16.dp)
            .height(48.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (led) Led(id in Store.mix, name, onClick = { Store.toggleMix(id); Playback.queueChanged() }) else Spacer(Modifier.width(40.dp))
        KText(name, Modifier.weight(1f), color = if (sel) K.text else K.dim, size = 15)
        Text(count.toString(), color = K.faint, fontSize = 12.sp)
    }
}

// --------------------------------------------------------------------------- menú de una canción

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TrackSheet(r: Row, onDismiss: () -> Unit, onDialog: (Dlg) -> Unit) {
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val t = r.track
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = state, containerColor = K.panel) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 16.dp).windowInsetsPadding(WindowInsets.navigationBars)) {
            KText(r.title, size = 17)
            val sub = listOf(r.artist, r.album).filter { it.isNotEmpty() }.joinToString(" · ")
            if (sub.isNotEmpty()) DimText(sub)
            if (t != null) {
                Spacer(Modifier.height(16.dp))
                Store.rev
                Stars(Store.stars(t.key), size = 30.dp, gap = 10.dp, onRate = { Store.setStars(t, it); Playback.queueChanged() })
                Spacer(Modifier.height(8.dp))
            }
            HorizontalDivider(Modifier.padding(vertical = 8.dp), color = K.line)
            if (t != null) {
                SheetAction(KIcons.Play, stringResource(R.string.play)) { onDismiss(); Playback.play(Store.view, t.key) }
                SheetAction(KIcons.PlaylistAdd, stringResource(R.string.add_to_playlist)) { onDismiss(); onDialog(Dlg.AddTo(listOf(t))) }
            }
            if (r.artist.isNotEmpty()) {
                SheetAction(KIcons.Person, stringResource(R.string.filter_artist, r.artist)) {
                    onDismiss(); Store.addTag(FilterTag(TagField.ARTIST, r.artist)); Store.setViewTo(Source.LIBRARY); Playback.queueChanged()
                }
            }
            if (r.album.isNotEmpty()) {
                SheetAction(KIcons.Album, stringResource(R.string.filter_album, r.album)) {
                    onDismiss(); Store.addTag(FilterTag(TagField.ALBUM, r.album)); Store.setViewTo(Source.LIBRARY); Playback.queueChanged()
                }
            }
            val pl = Store.playlist(Store.view)
            if (pl != null && r.entry != null) {
                SheetAction(KIcons.Remove, stringResource(R.string.remove_from_playlist)) { onDismiss(); Store.removeFromPlaylist(pl, r.index); Playback.queueChanged() }
            }
        }
    }
}

@Composable
private fun SheetAction(icon: androidx.compose.ui.graphics.vector.ImageVector, text: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).height(52.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, null, Modifier.size(22.dp), tint = K.dim)
        Spacer(Modifier.width(18.dp))
        KText(text, size = 15)
    }
}

// --------------------------------------------------------------------------- diálogos

@Composable
fun Dialogs(d: Dlg, onDone: (Dlg?) -> Unit) {
    val ctx = LocalContext.current
    val res = LocalResources.current
    when (d) {
        is Dlg.AddTo -> AlertDialog(
            onDismissRequest = { onDone(null) },
            title = { Text(stringResource(R.string.add_to_playlist)) },
            text = {
                LazyColumn(Modifier.heightIn(max = 360.dp)) {
                    item {
                        Row(Modifier.fillMaxWidth().clickable { onDone(Dlg.NewPlaylist(d.tracks)) }.height(48.dp), verticalAlignment = Alignment.CenterVertically) {
                            Icon(KIcons.Add, null, tint = K.accent); Spacer(Modifier.width(12.dp)); Text(stringResource(R.string.new_playlist_dots), color = K.accent)
                        }
                    }
                    items(Store.playlists, key = { it.name }) { p ->
                        Row(
                            Modifier.fillMaxWidth().clickable {
                                val n = Store.addToPlaylist(p, d.tracks)
                                Store.message = if (n == 0) res.getString(R.string.already_in, p.name) else res.getQuantityString(R.plurals.added_to, n, n, p.name)
                                Playback.queueChanged()
                                onDone(null)
                            }.height(48.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Spacer(Modifier.width(36.dp)); KText(p.name, Modifier.weight(1f)); Text(p.entries.size.toString(), color = K.faint, fontSize = 12.sp)
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = { onDone(null) }) { Text(stringResource(R.string.cancel)) } },
        )
        is Dlg.NewPlaylist -> NameDialog(stringResource(R.string.new_playlist), stringResource(R.string.my_playlist), stringResource(R.string.create), onCancel = { onDone(null) }) { name ->
            val p = Store.createPlaylist(name)
            if (d.then.isNotEmpty()) {
                val n = Store.addToPlaylist(p, d.then)
                Store.message = res.getQuantityString(R.plurals.added_to, n, n, p.name)
            }
            onDone(null)
        }
        is Dlg.Rename -> NameDialog(stringResource(R.string.rename), d.p.name, stringResource(R.string.rename), onCancel = { onDone(null) }) { name ->
            if (name != d.p.name && !Store.renamePlaylist(d.p, name)) Store.message = res.getString(R.string.name_taken, name)
            onDone(null)
        }
        is Dlg.Delete -> AlertDialog(
            onDismissRequest = { onDone(null) },
            title = { Text(stringResource(R.string.delete_playlist, d.p.name)) },
            text = { Text(stringResource(R.string.delete_playlist_body)) },
            confirmButton = { TextButton(onClick = { Store.deletePlaylist(d.p); Playback.queueChanged(); onDone(null) }) { Text(stringResource(R.string.delete), color = K.danger) } },
            dismissButton = { TextButton(onClick = { onDone(null) }) { Text(stringResource(R.string.cancel)) } },
        )
        Dlg.Folders -> FoldersDialog { onDone(null) }
        Dlg.Sync -> AlertDialog(
            onDismissRequest = { onDone(null) },
            title = { Text(stringResource(R.string.sync_with_pc)) },
            text = { Text(stringResource(R.string.sync_body), modifier = Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton(onClick = { onDone(null) }) { Text(stringResource(R.string.ok)) } },
        )
        Dlg.About -> AlertDialog(
            onDismissRequest = { onDone(null) },
            title = { Text("Kachiri ${BuildConfig.VERSION_NAME}") },
            text = { Text(stringResource(R.string.about_body)) },
            confirmButton = { TextButton(onClick = { onDone(null) }) { Text(stringResource(R.string.ok)) } },
            dismissButton = {
                TextButton(onClick = {
                    runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/dusthandler/Kachiri"))) }
                }) { Text(stringResource(R.string.source_code)) }
            },
        )
    }
}

@Composable
private fun NameDialog(title: String, initial: String, action: String, onCancel: () -> Unit, onOk: (String) -> Unit) {
    var text by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(initial, androidx.compose.ui.text.TextRange(0, initial.length))) }
    val fr = remember { FocusRequester() }
    LaunchedEffect(Unit) { fr.requestFocus() }
    AlertDialog(
        onDismissRequest = onCancel,
        title = { Text(title) },
        text = {
            OutlinedTextField(
                text, { text = it }, singleLine = true, modifier = Modifier.focusRequester(fr),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { if (text.text.isNotBlank()) onOk(text.text.trim()) }),
            )
        },
        confirmButton = { TextButton(onClick = { if (text.text.isNotBlank()) onOk(text.text.trim()) }) { Text(action) } },
        dismissButton = { TextButton(onClick = onCancel) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun FoldersDialog(onClose: () -> Unit) {
    var folders by remember { mutableStateOf<List<Pair<String, Int>>?>(null) }
    var excluded by remember { mutableStateOf(Store.excluded) }
    LaunchedEffect(Unit) { Store.musicFolders { folders = it } }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(stringResource(R.string.music_folders)) },
        text = {
            Column {
                Text(stringResource(R.string.folders_body), color = K.dim, fontSize = 13.sp)
                Spacer(Modifier.height(8.dp))
                val list = folders
                if (list == null) Text(stringResource(R.string.loading), color = K.faint)
                else LazyColumn(Modifier.heightIn(max = 380.dp)) {
                    items(list, key = { it.first }) { (f, n) ->
                        val on = excluded.none { f.startsWith(it) }
                        Row(
                            Modifier.fillMaxWidth().clickable {
                                excluded = if (on) excluded + f else excluded.filterNot { f.startsWith(it) || it.startsWith(f) }.toSet()
                            },
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(on, null, colors = CheckboxDefaults.colors(checkedColor = K.accent, checkmarkColor = K.bar))
                            Spacer(Modifier.width(8.dp))
                            Column(Modifier.weight(1f)) {
                                KText(f.trimEnd('/'), size = 14)
                                Text(pluralStringResource(R.plurals.songs, n, n), color = K.faint, fontSize = 12.sp)
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = { Store.changeExcluded(excluded); onClose() }) { Text(stringResource(R.string.ok)) } },
        dismissButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.cancel)) } },
    )
}
