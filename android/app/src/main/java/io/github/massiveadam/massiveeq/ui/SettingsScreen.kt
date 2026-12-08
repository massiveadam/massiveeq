package io.github.massiveadam.massiveeq.ui

import android.annotation.SuppressLint
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import io.github.massiveadam.massiveeq.AndroidRelease
import io.github.massiveadam.massiveeq.ApkUpdates
import io.github.massiveadam.massiveeq.BuildConfig
import io.github.massiveadam.massiveeq.Controller
import io.github.massiveadam.massiveeq.Player
import kotlinx.coroutines.delay

@Composable
internal fun SettingsScreen(controller: Controller, updates: ApkUpdates, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val engine by controller.state.collectAsState()
    val settings by controller.settings.collectAsState()
    var players by remember { mutableStateOf<List<Player>>(emptyList()) }

    // Live coverage while this screen is open.
    LaunchedEffect(engine.connected, engine.running) {
        while (true) {
            players = controller.players()
            controller.refreshStatus()
            delay(1500)
        }
    }

    Column(modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        AccountSection(controller)

        Section("PLAYING NOW")
        Text(
            "Every app playing right now, and whether its sound goes through the EQ.",
            style = Type.label,
            modifier = Modifier.padding(horizontal = 16.dp),
        )
        Spacer(Modifier.height(8.dp))
        when {
            !engine.connected -> Note("Turn MassiveEQ on to check coverage.")
            players.isEmpty() -> Note("Nothing is playing. Start music or a video in any app.")
            else -> players.forEach { PlayerRow(it) }
        }

        Section("AUDIO TO EQUALIZE")
        Toggle("Music and video", "Always on: what apps mark as media.", checked = true, enabled = false) {}
        Toggle("Games", "Adds a little latency to game sound.", settings.games) { on ->
            controller.updateSettings { it.copy(games = on) }
        }
        Toggle("Unlabeled app audio", "Apps that don't say what they play; usually music players and browsers.", settings.unlabeled) { on ->
            controller.updateSettings { it.copy(unlabeled = on) }
        }
        Text(
            "Calls, notifications, alarms, navigation and the assistant are never equalized: " +
                "Android doesn't allow capturing them. Apps that don't allow their audio to be " +
                "captured, such as some video apps with copy protection, also play unprocessed. " +
                "The list above shows which apps those are.",
            style = Type.label,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )

        Section("SETUP")
        val setup = rememberSetup(engine) { controller.requestShizukuPermission() }
        setup.forEach { item -> SetupRow(item) }
        Text(
            "After a reboot, start Shizuku again; MassiveEQ reconnects by itself.",
            style = Type.label,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )

        Section("ENGINE")
        val info = engine.info
        Readouts(
            listOf(
                "STATE" to if (engine.running) "running" else if (engine.connected) "connected" else "off",
                "RATE" to if (info.sampleRate > 0) "${info.sampleRate / 1000.0} kHz" else "—",
                "FILTER DELAY" to if (info.sampleRate > 0) String.format("%.1f ms", info.latencyFrames * 1000.0 / info.sampleRate) else "—",
                "UNDERRUNS" to "${info.underruns}",
            ),
        )
        Section("UPDATES")
        Note("Installed version ${BuildConfig.VERSION_NAME}")
        if (updates.canCheck) {
            Toggle("Check automatically", "Check GitHub for a new APK when MassiveEQ opens.", updates.automatic) {
                updates.setAutomaticChecks(it)
            }
            val checking = updates.status == ApkUpdates.Status.Checking
            Pill(
                if (checking) "Checking…" else "Check now",
                enabled = !checking,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                onClick = updates::checkNow,
            )
            if (updates.status == ApkUpdates.Status.Failed) {
                Note("Couldn't check GitHub. Try again later.")
            }
            val release = updates.available
            if (release != null) {
                Link("Download update $release", release.downloadUrl, Modifier.padding(horizontal = 16.dp))
            } else if (updates.status == ApkUpdates.Status.Finished) {
                Note("You're up to date.")
            }
        }
        Section("ABOUT")
        Column(Modifier.padding(horizontal = 16.dp)) {
            Text(
                "MassiveEQ is free and open source. If it's useful to you, a donation helps keep sync running.",
                style = Type.label,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                Link("SUPPORT MASSIVEEQ", Links.SUPPORT)
                Link("WEBSITE", Links.WEBSITE)
                Link("PRIVACY", Links.PRIVACY)
                Link("SOURCE", Links.SOURCE)
            }
        }
        BottomSafeSpace()
    }
}

@Composable
internal fun ApkUpdatePrompt(release: AndroidRelease, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val uriHandler = LocalUriHandler.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("MassiveEQ $release is available", style = Type.title) },
        text = { Text("Download the signed APK from GitHub and open it to install the update.") },
        confirmButton = {
            TextButton(onClick = {
                try {
                    uriHandler.openUri(release.downloadUrl)
                    onDismiss()
                } catch (_: IllegalArgumentException) {
                    Toast.makeText(context, "Couldn't open the GitHub download.", Toast.LENGTH_SHORT).show()
                }
            }) { Text("Download update") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Not now") } },
    )
}

@Composable
private fun PlayerRow(player: Player) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 3.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(Palette.surface)
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.layout.Box(
            Modifier.size(8.dp).clip(CircleShape).background(if (player.processed) Palette.green else Palette.red),
        )
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Text(player.label, style = Type.value, maxLines = 1)
            Text(
                "${player.usage.uppercase()} · ${if (player.processed) "EQUALIZED" else player.reason.uppercase()}",
                style = Type.label.copy(color = if (player.processed) Palette.green else Palette.muted),
                maxLines = 2,
            )
        }
    }
}

@Composable
private fun Toggle(title: String, detail: String, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = Type.value)
            Text(detail, style = Type.label)
        }
        Switch(
            checked = checked,
            onCheckedChange = onChange,
            enabled = enabled,
            colors = SwitchDefaults.colors(checkedTrackColor = Palette.accent, checkedThumbColor = Palette.onAccent),
        )
    }
}

@Composable
private fun Note(text: String) {
    Text(text, style = Type.body.copy(color = Palette.muted), modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
}

@Composable
private fun Readouts(rows: List<Pair<String, String>>) {
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        rows.forEach { (k, v) ->
            Row {
                Text(k, style = Type.label, modifier = Modifier.weight(1f))
                Text(v, style = Type.value)
            }
        }
    }
}

@SuppressLint("BatteryLife")
/** One setup check: a status dot, what it means, and a button to fix it. */
@Composable
private fun SetupRow(item: SetupItem) {
    val context = LocalContext.current
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.layout.Box(
            Modifier.size(8.dp).clip(CircleShape).background(if (item.ok) Palette.green else Palette.red),
        )
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(item.title, style = Type.value)
            Text(item.detail, style = Type.label.copy(color = if (item.ok) Palette.muted else Palette.text))
        }
        item.action?.let { action ->
            Spacer(Modifier.width(8.dp))
            Pill(action, active = true) { item.fix(context) }
        }
    }
}
