package com.dusthandler.kachiri

import android.Manifest
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.provider.Settings
import androidx.activity.compose.setContent
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.dusthandler.kachiri.ui.KachiriTheme
import com.dusthandler.kachiri.ui.MainScreen
import com.google.common.util.concurrent.ListenableFuture

class MainActivity : AppCompatActivity() {
    private var controller: ListenableFuture<MediaController>? = null
    private var pendingOpen: Intent? = null
    private var asked = false

    private val audioPermission =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) Manifest.permission.READ_MEDIA_AUDIO
        else Manifest.permission.READ_EXTERNAL_STORAGE

    private val askPermissions = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onPermissionChanged()
        if (!Store.hasPermission && asked && !shouldShowRequestPermissionRationale(audioPermission)) {
            // Denegado para siempre: solo se puede cambiar en los ajustes de la app.
            Store.message = getString(R.string.permission_settings)
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        }
        asked = true
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Kachiri es siempre oscuro: los iconos del sistema van claros aunque el móvil esté en modo claro.
        enableEdgeToEdge(SystemBarStyle.dark(Color.TRANSPARENT), SystemBarStyle.dark(Color.TRANSPARENT))
        Store.init(this)
        Store.hasPermission = hasAudioPermission()
        if (Store.hasPermission) Store.startLibrary()
        setContent { KachiriTheme { MainScreen(onAskPermission = ::askForPermissions) } }
        pendingOpen = intent?.takeIf { it.action == Intent.ACTION_VIEW && it.data != null }
    }

    override fun onStart() {
        super.onStart()
        // Conectar con el servicio de reproducción (lo crea si no existe).
        val token = SessionToken(this, ComponentName(this, PlaybackService::class.java))
        val f = MediaController.Builder(this, token).buildAsync()
        controller = f
        f.addListener({ openPending() }, ContextCompat.getMainExecutor(this))
    }

    override fun onResume() {
        super.onResume()
        val had = Store.hasPermission
        Store.hasPermission = hasAudioPermission()
        if (Store.hasPermission && !had) Store.startLibrary() else if (Store.hasPermission) Store.refreshFromDisk()
    }

    override fun onStop() {
        Playback.saveResume()
        controller?.let { MediaController.releaseFuture(it) }
        controller = null
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.action == Intent.ACTION_VIEW && intent.data != null) {
            pendingOpen = intent
            if (Playback.ready) openPending()
        }
    }

    private fun hasAudioPermission() =
        ContextCompat.checkSelfPermission(this, audioPermission) == PackageManager.PERMISSION_GRANTED

    private fun askForPermissions() {
        val perms = buildList {
            add(audioPermission)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) add(Manifest.permission.POST_NOTIFICATIONS)
        }
        asked = true
        askPermissions.launch(perms.toTypedArray())
    }

    private fun onPermissionChanged() {
        val had = Store.hasPermission
        Store.hasPermission = hasAudioPermission()
        if (Store.hasPermission && !had) Store.startLibrary()
    }

    /** Un audio abierto desde otra app: suena sin añadirse a la biblioteca. */
    private fun openPending() {
        val i = pendingOpen ?: return
        if (!Playback.ready) return
        pendingOpen = null
        val uri = i.data ?: return
        var name = uri.lastPathSegment ?: "Audio"
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0)?.let { name = it }
            }
        }
        Playback.playLoose(uri, name.substringBeforeLast('.'), i.type ?: contentResolver.getType(uri) ?: "audio/*")
        Store.setViewTo(Source.LOOSE)
    }
}
