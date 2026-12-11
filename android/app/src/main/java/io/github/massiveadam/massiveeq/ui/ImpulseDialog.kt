package io.github.massiveadam.massiveeq.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import io.github.massiveadam.massiveeq.ChannelSelection
import io.github.massiveadam.massiveeq.Convolution
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * Choose or remove the profile's impulse response. Parametric filters stay
 * and apply on top of it, as on the desktop.
 */
@Composable
fun ImpulseDialog(model: EditorModel, current: Convolution?, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var channels by remember { mutableStateOf(current?.channels ?: ChannelSelection.All) }
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }

    fun apply(path: String?) = scope.launch {
        busy = true
        problem = model.setImpulse(path, channels)
        busy = false
        if (problem == null) onDismiss()
    }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            busy = true
            val copy = withContext(Dispatchers.IO) { runCatching { copyToCache(context, uri) } }
            copy.onSuccess { file ->
                problem = model.setImpulse(file.absolutePath, channels)
                withContext(Dispatchers.IO) { file.delete() }
                if (problem == null) onDismiss()
            }.onFailure { problem = "Could not read the file: ${it.message}" }
            busy = false
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Impulse response", style = Type.title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    current?.let { it.path.substringAfterLast('/') } ?: "None. Choose a WAV, AIFF or CAF file up to 10 seconds.",
                    style = Type.note,
                )
                Text("PLAYS ON", style = Type.label)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for ((choice, label) in listOf(
                        ChannelSelection.All to "L+R",
                        ChannelSelection.Left to "L",
                        ChannelSelection.Right to "R",
                    )) {
                        Pill(label, active = channels == choice, enabled = !busy) { channels = choice }
                    }
                }
                Text(
                    "Applies to the next file you choose. Stereo and true-stereo files always feed both ears. " +
                        "The EQ bands apply on top of the impulse response.",
                    style = Type.note,
                )
                problem?.let { Text(it, style = Type.note.copy(color = Palette.error)) }
            }
        },
        confirmButton = {
            TextButton(onClick = { picker.launch(arrayOf("audio/*")) }, enabled = !busy) {
                Text(if (current == null) "Choose file" else "Replace")
            }
        },
        dismissButton = {
            Row {
                if (current != null) {
                    TextButton(onClick = { apply(null) }, enabled = !busy) { Text("Remove") }
                }
                TextButton(onClick = onDismiss, enabled = !busy) { Text("Close") }
            }
        },
    )
}

/** Copies a picked file into the cache under its own name, which becomes the asset's name. */
private fun copyToCache(context: Context, uri: Uri): File {
    val resolver = context.contentResolver
    val displayName = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0) else null
    }
    val name = safeFileName(displayName ?: "impulse.wav")
    val dir = File(context.cacheDir, "impulse-import").apply { mkdirs() }
    val file = File(dir, name)
    resolver.openInputStream(uri)?.use { input ->
        file.outputStream().use { output ->
            val buffer = ByteArray(64 * 1024)
            var total = 0L
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                total += read
                if (total > MAX_IMPULSE_BYTES) {
                    file.delete()
                    error("the file is larger than 64 MB")
                }
                output.write(buffer, 0, read)
            }
        }
    } ?: error("the file could not be opened")
    return file
}

/** A plain file name that profile sync accepts (`is_sync_path` in massiveeq-core). */
internal fun safeFileName(name: String): String {
    val cleaned = name.substringAfterLast('/').substringAfterLast('\\')
        .filter { (it in 'a'..'z') || (it in 'A'..'Z') || (it in '0'..'9') || it in " ._()+,-" }
        .trim()
        .trimStart('.')
    return cleaned.ifEmpty { "impulse.wav" }.take(100)
}

// A 10-second, four-channel, 32-bit file at 384 kHz is about 61 MB.
private const val MAX_IMPULSE_BYTES = 64L * 1024 * 1024
