package io.github.massiveadam.massiveeq.ui

import android.content.Context
import androidx.compose.ui.text.style.TextOverflow
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.Controller
import io.github.massiveadam.massiveeq.ProfileInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val MAX_IMPORT_BYTES = 4 * 1024 * 1024

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LibraryScreen(controller: Controller, onOpen: (ProfileInfo) -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val library by controller.libraryState.collectAsState()
    val engine by controller.state.collectAsState()
    val scope = rememberCoroutineScope()
    var message by remember { mutableStateOf<String?>(null) }
    var creating by remember { mutableStateOf(false) }
    var pasting by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<ProfileInfo?>(null) }
    var deleting by remember { mutableStateOf<ProfileInfo?>(null) }

    fun import(name: String, text: String) = scope.launch {
        message = runCatching { controller.withLibrary { it.importText(name, text) } }
            .fold({ controller.libraryChanged(); "Imported ${it.name}" }, { "Import failed: ${it.message}" })
    }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            val read = withContext(Dispatchers.IO) { runCatching { readText(context, uri) } }
            read.onSuccess { (name, text) -> import(name, text) }
                .onFailure { message = "Could not read the file: ${it.message}" }
        }
    }

    Column(modifier.fillMaxSize()) {
        // A flow row so that with large system fonts the buttons drop below the
        // title instead of squeezing it to a letter per line.
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Text("PROFILES", style = Type.label, maxLines = 1, modifier = Modifier.weight(1f))
            Pill("NEW") { creating = true }
            Pill("IMPORT") { picker.launch(arrayOf("text/*", "application/octet-stream")) }
            Pill("PASTE") { pasting = true }
        }
        message?.let {
            Text(it, style = Type.note.copy(color = Palette.accentText), modifier = Modifier.padding(horizontal = 16.dp))
        }
        LazyColumn(
            Modifier.weight(1f),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(
                start = 12.dp, end = 12.dp, top = 12.dp, bottom = bottomSafePadding(),
            ),
        ) {
            items(library.profiles, key = { it.id }) { profile ->
                val outputs = library.assignments.filterValues { it == profile.id }.keys
                val onCurrent = engine.output?.key in outputs
                ProfileRow(
                    profile = profile,
                    usedOn = outputs.size,
                    onCurrent = onCurrent,
                    currentOutput = engine.output?.label,
                    onOpen = { onOpen(profile) },
                    onUse = { engine.output?.let { controller.assign(it.key, profile.id) } },
                    onRename = { renaming = profile },
                    onExport = { share(context, profile) },
                    onDelete = { deleting = profile },
                )
                Spacer(Modifier.height(8.dp))
            }
        }
    }

    if (creating) {
        NameDialog("New profile", "", onDismiss = { creating = false }) { name ->
            creating = false
            scope.launch {
                runCatching { controller.withLibrary { it.create(name.trim()) } }
                    .onSuccess { controller.libraryChanged(); onOpen(it) }
                    .onFailure { message = it.message }
            }
        }
    }
    if (pasting) {
        PasteDialog(onDismiss = { pasting = false }) { name, text ->
            pasting = false
            import(name, text)
        }
    }
    renaming?.let { profile ->
        NameDialog("Rename profile", profile.name, onDismiss = { renaming = null }) { name ->
            renaming = null
            scope.launch {
                runCatching { controller.withLibrary { it.put(profile.id, name.trim(), profile.text, profile.manualTrimDb) } }
                    .onSuccess { controller.libraryChanged() }
                    .onFailure { message = it.message }
            }
        }
    }
    deleting?.let { profile ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete ${profile.name}?", style = Type.title) },
            text = { Text("Outputs that use it will play unprocessed.", style = Type.body) },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    scope.launch {
                        runCatching { controller.withLibrary { it.delete(profile.id) } }
                            .onSuccess { controller.libraryChanged() }
                            .onFailure { message = it.message }
                    }
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun ProfileRow(
    profile: ProfileInfo,
    usedOn: Int,
    onCurrent: Boolean,
    currentOutput: String?,
    onOpen: () -> Unit,
    onUse: () -> Unit,
    onRename: () -> Unit,
    onExport: () -> Unit,
    onDelete: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(if (onCurrent) Palette.raised else Palette.surface)
            .clickable(onClick = onOpen)
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(profile.name, style = Type.value, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                buildString {
                    if (onCurrent) append("PLAYING ON ${currentOutput?.uppercase()}")
                    else if (usedOn > 0) append("USED ON $usedOn OUTPUT${if (usedOn > 1) "S" else ""}")
                    else append("NOT ASSIGNED")
                    if (!profile.activatable) append(" · CANNOT PLAY")
                },
                style = Type.label.copy(color = if (onCurrent) Palette.green else Palette.muted),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (!onCurrent && currentOutput != null && profile.activatable) {
            Pill("USE") { onUse() }
            Spacer(Modifier.width(6.dp))
        }
        Box {
            Pill("⋯") { menu = true }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(text = { Text("Rename") }, onClick = { menu = false; onRename() })
                DropdownMenuItem(text = { Text("Export / share") }, onClick = { menu = false; onExport() })
                DropdownMenuItem(text = { Text("Delete") }, onClick = { menu = false; onDelete() })
            }
        }
    }
}

@Composable
private fun PasteDialog(onDismiss: () -> Unit, onImport: (String, String) -> Unit) {
    var name by remember { mutableStateOf("") }
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Paste a profile", style = Type.title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value = name, onValueChange = { name = it }, label = { Text("Name") }, singleLine = true)
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text("Equalizer APO text") },
                    textStyle = TextStyle(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, fontSize = 12.sp),
                    minLines = 6,
                    maxLines = 12,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { onImport(name.trim().ifEmpty { "Pasted profile" }, text) }, enabled = text.isNotBlank()) {
                Text("Import")
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

private fun readText(context: Context, uri: Uri): Pair<String, String> {
    val resolver = context.contentResolver
    val displayName = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0) else null
    } ?: "Imported profile"
    val bytes = resolver.openInputStream(uri)?.use { input ->
        val data = input.readNBytes(MAX_IMPORT_BYTES + 1)
        require(data.size <= MAX_IMPORT_BYTES) { "the file is larger than 4 MB" }
        data
    } ?: error("the file could not be opened")
    return displayName.substringBeforeLast('.') to bytes.toString(Charsets.UTF_8)
}

private fun share(context: Context, profile: ProfileInfo) {
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_SUBJECT, "${profile.name}.txt")
        putExtra(Intent.EXTRA_TITLE, profile.name)
        putExtra(Intent.EXTRA_TEXT, profile.text)
    }
    context.startActivity(Intent.createChooser(send, "Export ${profile.name}"))
}
