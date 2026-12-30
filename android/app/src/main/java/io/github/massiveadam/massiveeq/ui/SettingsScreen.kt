package io.github.massiveadam.massiveeq.ui

import java.util.Locale
import android.annotation.SuppressLint
import android.widget.Toast
import androidx.compose.ui.text.style.TextOverflow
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
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.AndroidRelease
import io.github.massiveadam.massiveeq.ApkUpdates
import io.github.massiveadam.massiveeq.BuildConfig
import io.github.massiveadam.massiveeq.Controller
import io.github.massiveadam.massiveeq.Player
import io.github.massiveadam.massiveeq.PlaybackMode
import io.github.massiveadam.massiveeq.ProjectionEngine
import kotlinx.coroutines.delay

@Composable
internal fun SettingsScreen(controller: Controller, updates: ApkUpdates, editor: EditorModel, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val engine by controller.state.collectAsState()
    val settings by controller.settings.collectAsState()
    val editing by editor.state.collectAsState()
    var players by remember { mutableStateOf<List<Player>>(emptyList()) }
    val setup = rememberSetup(engine) { controller.requestShizukuPermission() }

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

        SettingsSection("PLAYBACK MODE")
        Row(Modifier.padding(horizontal = Gutter), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill("SHIZUKU", active = engine.mode == PlaybackMode.Shizuku) {
                controller.selectMode(PlaybackMode.Shizuku)
            }
            Pill("PLAYBACK CAPTURE", active = engine.mode == PlaybackMode.PlaybackCapture) {
                controller.selectMode(PlaybackMode.PlaybackCapture)
            }
        }
        if (engine.mode == PlaybackMode.PlaybackCapture) {
            Note("Experimental. No Shizuku service. Allow Android playback capture each time you turn EQ on.")
            if (!setup.first().ok) {
                Note("From a connected computer, run this once, then return here.")
                androidx.compose.foundation.text.selection.SelectionContainer {
                    Note("adb shell pm grant ${context.packageName} ${ProjectionEngine.DUMP_PERMISSION}")
                }
            }
            Note(
                "Note: android.permission.DUMP lets an app read diagnostic dumps from Android system " +
                    "services, not only audio routing. MassiveEQ only reads media.audio_policy to " +
                    "identify captured sessions. Revoke it anytime with adb shell pm revoke.",
            )
            engine.captureStatus?.let { Note(it) }
        } else {
            Note("Routes supported playback directly through MassiveEQ using Shizuku.")
        }

        SettingsSection("PLAYING NOW")
        Text(
            "Every app playing right now, and whether its sound goes through the EQ.",
            style = SettingsType.note,
            modifier = Modifier.padding(horizontal = 16.dp),
        )
        Spacer(Modifier.height(8.dp))
        when {
            !engine.connected -> Note("Turn MassiveEQ on to check coverage.")
            players.isEmpty() -> Note("Nothing is playing. Start music or a video in any app.")
            else -> players.forEach { PlayerRow(it) }
        }

        SettingsSection("AUDIO TO EQUALIZE")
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
            style = SettingsType.note,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        )

        SettingsSection("EDITOR")
        // Saved with the profile, so it syncs and follows it between outputs.
        // It waits for the analysis, which holds the level manual starts from.
        Toggle(
            "Manual preamp",
            if (editing.profileId == null) "Open a profile to change this."
            else "Plays ${editing.name} at the level you set with OUTPUT, without automatic gain. A limiter still stops peaks.",
            checked = editing.document.manualPreamp,
            enabled = editing.profileId != null && editing.analysis != null,
            onChange = editor::setManualPreamp,
        )
        Toggle(
            "Text editing",
            "Adds a TEXT button to the editor for editing a profile as Equalizer APO text.",
            settings.textEditor,
        ) { on -> controller.updateSettings { it.copy(textEditor = on) } }

        SettingsSection("SETUP")
        setup.forEach { item -> SetupRow(item) }
        Text(
            if (engine.mode == PlaybackMode.Shizuku) "After a reboot, start Shizuku again. MassiveEQ reconnects."
            else "After a reboot or if Android ends capture, turn EQ on again to grant a new session.",
            style = SettingsType.note,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )

        SettingsSection("ENGINE")
        val info = engine.info
        Readouts(
            listOf(
                "STATE" to if (engine.running) "running" else if (engine.connected) "connected" else "off",
                "RATE" to if (info.sampleRate > 0) "${info.sampleRate / 1000.0} kHz" else "—",
                "FILTER DELAY" to if (info.sampleRate > 0) String.format(Locale.ROOT, "%.1f ms", info.latencyFrames * 1000.0 / info.sampleRate) else "—",
                "UNDERRUNS" to "${info.underruns}",
            ),
        )
        SettingsSection("UPDATES")
        Note("Installed version ${BuildConfig.VERSION_NAME}")
        if (updates.canCheck) {
            Toggle("Check automatically", "Off unless you turn it on. Checks GitHub for a new APK at most once a day when MassiveEQ opens.", updates.automatic) {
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
                Link("Get update $release", release.pageUrl, Modifier.padding(horizontal = 16.dp))
            } else if (updates.status == ApkUpdates.Status.Finished) {
                Note("You're up to date.")
            }
        } else if (!BuildConfig.DEBUG) {
            Note("Updates come from the app or store that installed MassiveEQ.")
        }
        SettingsSection("ABOUT")
        Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                "MassiveEQ is free and open source.",
                style = SettingsType.note,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                Link("WEBSITE", Links.WEBSITE)
                Link("PRIVACY", Links.PRIVACY)
                Link("SOURCE", Links.SOURCE)
                Link("LICENSES", Links.LICENSES)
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
        text = { Text("Open the release on GitHub, download the signed APK and open it to install the update. Your profiles and settings are kept.") },
        confirmButton = {
            TextButton(onClick = {
                try {
                    uriHandler.openUri(release.pageUrl)
                    onDismiss()
                } catch (_: IllegalArgumentException) {
                    Toast.makeText(context, "Couldn't open the GitHub release.", Toast.LENGTH_SHORT).show()
                }
            }) { Text("Open release") }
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
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(player.label, style = SettingsType.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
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
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 12.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(title, style = SettingsType.title)
            Text(detail, style = SettingsType.note)
        }
        Switch(
            checked = checked,
            onCheckedChange = onChange,
            enabled = enabled,
            colors = SwitchDefaults.colors(checkedTrackColor = Palette.accent, checkedThumbColor = Palette.onAccent),
        )
    }
}

/** Settings reads as a page of options, so its text runs a step larger than the editor's. */
internal object SettingsType {
    val title = Type.value.copy(fontSize = 16.sp)
    val note = Type.note.copy(fontSize = 14.sp, lineHeight = 20.sp)
    val section = Type.label.copy(fontSize = 11.sp)
}

@Composable
internal fun SettingsSection(title: String, first: Boolean = false) {
    Column(Modifier.fillMaxWidth().padding(top = if (first) 8.dp else 28.dp, bottom = 10.dp)) {
        if (!first) androidx.compose.foundation.layout.Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
        Text(title, style = SettingsType.section, modifier = Modifier.padding(start = Gutter, top = if (first) 0.dp else 20.dp))
    }
}

@Composable
private fun Note(text: String) {
    Text(text, style = SettingsType.note, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
}

@Composable
private fun Readouts(rows: List<Pair<String, String>>) {
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        rows.forEach { (k, v) ->
            Row {
                Text(k, style = SettingsType.section, modifier = Modifier.weight(1f))
                Text(v, style = SettingsType.section.copy(color = Palette.text, fontSize = 13.sp))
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
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(item.title, style = SettingsType.title)
            Text(item.detail, style = SettingsType.note.copy(color = if (item.ok) Palette.muted else Palette.text))
        }
        item.action?.let { action ->
            Spacer(Modifier.width(8.dp))
            Pill(action, active = true) { item.fix(context) }
        }
    }
}
