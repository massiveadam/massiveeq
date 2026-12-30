package io.github.massiveadam.massiveeq

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.IBinder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Keeps the app process (and with it the engine connection) alive while
 * systemwide EQ is on, and shows what is playing with quick controls.
 */
class ControllerService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var projection: MediaProjection? = null
    private val controller get() = (application as App).controller

    override fun onCreate() {
        super.onCreate()
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW),
        )
        scope.launch {
            controller.state
                .map { it.copy(error = null) }
                .distinctUntilChanged()
                // Turning EQ off stops this service. Posting the "off" state
                // as it stops could land after the removal and leave a stale
                // notification behind.
                .filter { it.enabled }
                .collect { manager.notify(NOTIFICATION, build(it)) }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_CAPTURE) {
            if (projection != null) return START_NOT_STICKY
            try {
                // Android requires this foreground type before getMediaProjection,
                // and requires fresh consent data from the visible activity.
                startForeground(NOTIFICATION, build(controller.state.value), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
                val consent = checkNotNull(intent.getParcelableExtra(EXTRA_CONSENT, Intent::class.java))
                val token = checkNotNull(getSystemService(MediaProjectionManager::class.java)
                    .getMediaProjection(Activity.RESULT_OK, consent))
                projection = token
                controller.onPlaybackCaptureGranted(token)
            } catch (error: RuntimeException) {
                controller.capturePermissionDenied(error.message ?: "Could not start playback capture.")
                stopSelf(startId)
            }
            return START_NOT_STICKY
        }

        if (projection == null) {
            val state = controller.state.value
            startForeground(NOTIFICATION, build(state), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            if (state.mode != PlaybackMode.Shizuku || !state.enabled) {
                stopSelf(startId)
                return START_NOT_STICKY
            }
        }
        when (intent?.action) {
            ACTION_FILTERS -> controller.toggleFiltersOff()
            ACTION_OFF -> controller.disable()
        }
        return if (projection == null) START_STICKY else START_NOT_STICKY
    }

    override fun onDestroy() {
        scope.cancel()
        projection?.let {
            // Also handles Android's explicit stop from its foreground service UI.
            controller.captureEnded(it, null)
            runCatching { it.stop() }
        }
        stopForeground(STOP_FOREGROUND_REMOVE)
        getSystemService(NotificationManager::class.java).cancel(NOTIFICATION)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun build(state: EngineState): Notification {
        val title = when {
            state.mode == PlaybackMode.Shizuku && state.shizuku == ShizukuState.NotRunning -> getString(R.string.status_shizuku_not_running)
            state.mode == PlaybackMode.Shizuku && state.shizuku == ShizukuState.NeedsPermission -> getString(R.string.status_shizuku_permission)
            state.stopped -> getString(R.string.status_stopped)
            !state.running -> getString(R.string.status_starting)
            state.globalBypass || state.profileName == null -> getString(R.string.status_unprocessed)
            state.filtersOff -> getString(R.string.status_filters_off, state.profileName)
            else -> state.profileName
        }
        val text = state.output?.label ?: getString(R.string.status_no_output)
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(0xFF35E08F.toInt())
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(
                Notification.Action.Builder(
                    null,
                    getString(if (state.filtersOff) R.string.action_filters_on else R.string.action_filters_off),
                    action(ACTION_FILTERS),
                ).build(),
            )
            .addAction(Notification.Action.Builder(null, getString(R.string.action_turn_off), action(ACTION_OFF)).build())
            .build()
    }

    private fun action(name: String) = PendingIntent.getService(
        this, name.hashCode(), Intent(this, ControllerService::class.java).setAction(name), PendingIntent.FLAG_IMMUTABLE,
    )

    companion object {
        fun playbackCaptureIntent(context: Context, consent: Intent) =
            Intent(context, ControllerService::class.java).setAction(ACTION_CAPTURE).putExtra(EXTRA_CONSENT, consent)

        private const val ACTION_CAPTURE = "io.github.massiveadam.massiveeq.PLAYBACK_CAPTURE"
        private const val EXTRA_CONSENT = "consent"
        private const val CHANNEL = "engine"
        private const val NOTIFICATION = 1
        private const val ACTION_FILTERS = "io.github.massiveadam.massiveeq.FILTERS"
        private const val ACTION_OFF = "io.github.massiveadam.massiveeq.OFF"
    }
}
