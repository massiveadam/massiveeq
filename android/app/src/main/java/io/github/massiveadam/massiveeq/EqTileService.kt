package io.github.massiveadam.massiveeq

import android.app.ForegroundServiceStartNotAllowedException
import android.app.PendingIntent
import android.content.Intent
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/** Quick Settings tile: turns systemwide EQ on and off. */
class EqTileService : TileService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var listening: Job? = null
    private val controller get() = (application as App).controller

    override fun onStartListening() {
        super.onStartListening()
        listening?.cancel()
        listening = scope.launch { controller.state.collect(::render) }
    }

    override fun onStopListening() {
        listening?.cancel()
        listening = null
        super.onStopListening()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    override fun onClick() {
        super.onClick()
        val state = controller.state.value
        when {
            state.enabled -> controller.disable()
            // Playback capture needs Android's consent screen, and Shizuku
            // problems need the app's guide.
            state.mode != PlaybackMode.Shizuku || state.shizuku != ShizukuState.Ready -> openApp()
            else -> try {
                controller.enable()
            } catch (_: ForegroundServiceStartNotAllowedException) {
                controller.disable()
                openApp()
            }
        }
    }

    private fun render(state: EngineState) {
        val tile = qsTile ?: return
        tile.state = if (state.enabled) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.subtitle = when {
            !state.enabled -> getString(R.string.tile_off)
            state.stopped -> getString(R.string.status_stopped)
            !state.running -> getString(R.string.status_starting)
            state.globalBypass || state.profileName == null -> getString(R.string.status_unprocessed)
            state.filtersOff -> getString(R.string.status_filters_off, state.profileName)
            else -> state.profileName
        }
        tile.updateTile()
    }

    private fun openApp() {
        val intent = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE))
    }
}
