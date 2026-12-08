package io.github.massiveadam.massiveeq.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import io.github.massiveadam.massiveeq.Controller
import io.github.massiveadam.massiveeq.LibraryState
import io.github.massiveadam.massiveeq.Output
import io.github.massiveadam.massiveeq.Outputs

/** Which profile each output plays, like the desktop's per-device assignments. */
@Composable
fun OutputsScreen(controller: Controller, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val library by controller.libraryState.collectAsState()
    val engine by controller.state.collectAsState()
    var revision by remember { mutableIntStateOf(0) }
    val known = remember(engine.output, revision) {
        val list = Outputs.known(context)
        engine.output?.let { current -> listOf(current) + list.filter { it.key != current.key } } ?: list
    }

    Column(modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text("ALL FILTERS OFF", style = Type.title)
                Text("Every output plays unprocessed", style = Type.label)
            }
            Switch(
                checked = library.globalBypass,
                onCheckedChange = { controller.setGlobalBypass(it) },
                colors = SwitchDefaults.colors(checkedTrackColor = Palette.accent, checkedThumbColor = Palette.onAccent),
            )
        }
        Section("OUTPUTS")
        if (known.isEmpty()) {
            Text(
                "Outputs appear here once audio plays through them.",
                style = Type.label,
                modifier = Modifier.padding(16.dp),
            )
        }
        known.forEach { output ->
            OutputRow(
                output = output,
                current = output.key == engine.output?.key,
                library = library,
                onAssign = { controller.assign(output.key, it) },
                onToggleBypass = {
                    if (output.key == engine.output?.key) controller.toggleFiltersOff()
                    else controller.setBypass(output.key, output.key !in library.bypassedDevices)
                },
                onForget = {
                    Outputs.forget(context, output.key)
                    revision++
                },
            )
            Spacer(Modifier.height(8.dp))
        }
        BottomSafeSpace()
    }
}

@Composable
private fun OutputRow(
    output: Output,
    current: Boolean,
    library: LibraryState,
    onAssign: (String?) -> Unit,
    onToggleBypass: () -> Unit,
    onForget: () -> Unit,
) {
    val assigned = library.assignments[output.key]?.let { id -> library.profiles.firstOrNull { it.id == id } }
    val bypassed = output.key in library.bypassedDevices
    var menu by remember { mutableStateOf(false) }
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (current) Palette.raised else Palette.surface)
            .padding(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(output.label, style = Type.value, maxLines = 1)
                Text(
                    if (current) "PLAYING NOW" else "LAST SEEN",
                    style = Type.label.copy(color = if (current) Palette.accentText else Palette.muted),
                )
            }
            if (!current) {
                Pill("FORGET") { onForget() }
            }
        }
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.weight(1f)) {
                Pill("${assigned?.name ?: "Unprocessed"} ▾", active = assigned != null) { menu = true }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Unprocessed") }, onClick = { menu = false; onAssign(null) })
                    library.profiles.filter { it.activatable }.forEach { profile ->
                        DropdownMenuItem(text = { Text(profile.name) }, onClick = { menu = false; onAssign(profile.id) })
                    }
                }
            }
            Spacer(Modifier.width(6.dp))
            Pill(if (bypassed) "FILTERS OFF" else "FILTERS ON", active = !bypassed, enabled = assigned != null) {
                onToggleBypass()
            }
        }
    }
}
