package io.github.massiveadam.massiveeq

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Brings the controller back after a reboot or an update when systemwide EQ
 * was on. App.onCreate does the work; this only wakes the process. The engine
 * connects once Shizuku is running again.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        (context.applicationContext as App).controller
    }
}
