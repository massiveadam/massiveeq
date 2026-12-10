package io.github.massiveadam.massiveeq.ui

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleResumeEffect
import io.github.massiveadam.massiveeq.EngineState
import io.github.massiveadam.massiveeq.PlaybackMode
import io.github.massiveadam.massiveeq.ProjectionEngine
import io.github.massiveadam.massiveeq.ShizukuState

/** Something the systemwide EQ needs that the phone isn't allowing yet. */
data class SetupItem(
    val title: String,
    val ok: Boolean,
    /** What is wrong and why it matters, or what's fine. */
    val detail: String,
    val action: String?,
    val fix: (Context) -> Unit = {},
)

/**
 * Every permission and setting the EQ depends on, rechecked whenever the app
 * comes back to the front (people fix these in system settings).
 */
@Composable
fun rememberSetup(engine: EngineState, requestShizuku: () -> Unit): List<SetupItem> {
    val context = LocalContext.current
    var resumes by remember { mutableIntStateOf(0) }
    LifecycleResumeEffect(Unit) {
        resumes++
        onPauseOrDispose { }
    }
    return remember(resumes, engine.mode, engine.shizuku) { setup(context, engine, requestShizuku) }
}

private fun setup(context: Context, engine: EngineState, requestShizuku: () -> Unit): List<SetupItem> {
    val audioSetup = if (engine.mode == PlaybackMode.PlaybackCapture) {
        if (ProjectionEngine.canReadRoutes(context)) {
            SetupItem("ADB setup", true, "Session discovery is allowed. Android asks for capture permission when you turn EQ on.", null)
        } else {
            SetupItem("ADB setup", false, "Allow session discovery with the one-time command in Settings.", null)
        }
    } else when (engine.shizuku) {
        ShizukuState.Ready -> SetupItem("Shizuku", true, "Connected.", null)
        ShizukuState.NotRunning -> SetupItem(
            "Shizuku", false, "Not running. Systemwide EQ runs through Shizuku; start it, then come back.", "OPEN",
        ) { it.packageManager.getLaunchIntentForPackage(SHIZUKU_PACKAGE)?.let(it::startActivity) }
        ShizukuState.NeedsPermission -> SetupItem(
            "Shizuku", false, "MassiveEQ isn't allowed to use Shizuku yet.", "ALLOW",
        ) { requestShizuku() }
    }

    val manager = context.getSystemService(NotificationManager::class.java)
    val permitted = context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
    val channelOff = manager.getNotificationChannel(ENGINE_CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE
    val notifications = when {
        !permitted || !manager.areNotificationsEnabled() -> SetupItem(
            "Notifications", false,
            "Blocked. You won't see what's playing or the quick Filters and Turn off controls.",
            "ALLOW",
        ) { openAppNotifications(it) }
        channelOff -> SetupItem(
            "Notifications", false,
            "The Systemwide EQ notification is turned off, so its controls are hidden.",
            "TURN ON",
        ) { openChannel(it) }
        else -> SetupItem("Notifications", true, "Shows what's playing, with quick controls.", null)
    }

    val unrestricted = context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)
    val battery = if (unrestricted) {
        SetupItem("Battery", true, "Unrestricted: Android won't stop the EQ to save power.", null)
    } else {
        SetupItem(
            "Battery", false,
            "Optimized: Android may stop the EQ in the background. Allow unrestricted use.",
            "ALLOW",
        ) { requestUnrestricted(it) }
    }
    return listOf(audioSetup, notifications, battery)
}

private fun openAppNotifications(context: Context) {
    val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
        .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
    runCatching { context.startActivity(intent) }.onFailure { openAppDetails(context) }
}

private fun openChannel(context: Context) {
    val intent = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
        .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
        .putExtra(Settings.EXTRA_CHANNEL_ID, ENGINE_CHANNEL)
    runCatching { context.startActivity(intent) }.onFailure { openAppNotifications(context) }
}

private fun openAppDetails(context: Context) {
    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${context.packageName}")))
}

fun requestUnrestricted(context: Context) {
    val intent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}"))
    runCatching { context.startActivity(intent) }
        .onFailure { context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }
}

/** The project's pages. Donations are voluntary; nothing in the app depends on them. */
object Links {
    const val WEBSITE = "https://massiveeq.org"
    const val PRIVACY = "https://massiveeq.org/privacy"
    const val SUPPORT = "https://liberapay.com/massiveadam"
    const val SOURCE = "https://github.com/massiveadam/massiveeq"
}

/** A small accent-coloured link that opens in the browser. */
@Composable
fun Link(label: String, url: String, modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier) {
    val context = LocalContext.current
    androidx.compose.material3.Text(
        label,
        style = Type.label.copy(color = Palette.accentText),
        modifier = modifier
            .clickable { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) } }
            .padding(vertical = 6.dp),
    )
}

/** The foreground notification's channel (ControllerService). */
const val ENGINE_CHANNEL = "engine"
const val SHIZUKU_PACKAGE = "moe.shizuku.privileged.api"
