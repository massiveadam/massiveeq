package io.github.massiveadam.massiveeq.ui

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.CurveKind
import io.github.massiveadam.massiveeq.CurveOverview
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * The profile's measurement and target: import each from a text file or
 * pasted text (`frequency, dB` per line, as squig.link, AutoEQ and REW
 * export), or remove it. Curves live in the profile folder and sync with it.
 */
@Composable
fun CurvesDialog(model: EditorModel, curves: CurveOverview, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    var picking by remember { mutableStateOf(CurveKind.Measurement) }
    var pasting by remember { mutableStateOf<CurveKind?>(null) }

    fun set(kind: CurveKind, write: (suspend () -> File)?) = scope.launch {
        busy = true
        problem = null
        val file = write?.let { runCatching { withContext(Dispatchers.IO) { it() } } }
        if (file?.isFailure == true) {
            problem = "Could not read the file: ${file.exceptionOrNull()?.message}"
        } else {
            val path = file?.getOrNull()
            problem = model.setCurve(kind, path?.absolutePath)
            path?.let { withContext(Dispatchers.IO) { it.delete() } }
        }
        busy = false
    }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        set(picking) { copyCurve(context, uri) }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Curves", style = Type.title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Text(
                    "Text with a frequency and dB value per line, as squig.link, AutoEQ and REW export. " +
                        "The graph shows the measurement, the target, and the measurement with this EQ in green.",
                    style = Type.note,
                )
                for (kind in listOf(CurveKind.Measurement, CurveKind.Target)) {
                    val loaded = if (kind == CurveKind.Measurement) curves.measurement else curves.target
                    val name = if (kind == CurveKind.Measurement) curves.measurementName else curves.targetName
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(if (kind == CurveKind.Measurement) "MEASUREMENT" else "TARGET", style = Type.label)
                        Text(
                            when {
                                !loaded -> "None"
                                name != null -> name
                                kind == CurveKind.Target && curves.targetRange -> "Loaded (range)"
                                kind == CurveKind.Measurement && curves.perEar -> "Loaded (left and right)"
                                else -> "Loaded"
                            },
                            style = Type.note,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Pill("FILE", enabled = !busy) {
                                picking = kind
                                picker.launch(arrayOf("text/*", "application/octet-stream"))
                            }
                            Pill("PASTE", enabled = !busy) { pasting = kind }
                            if (loaded) Pill("REMOVE", enabled = !busy, dim = true) { set(kind, null) }
                        }
                    }
                }
                problem?.let { Text(it, style = Type.note.copy(color = Palette.error)) }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text("Done") } },
    )

    pasting?.let { kind ->
        PasteCurveDialog(
            title = if (kind == CurveKind.Measurement) "Paste measurement" else "Paste target",
            onDismiss = { pasting = null },
            onPaste = { text ->
                pasting = null
                set(kind) { writeCurve(context, text) }
            },
        )
    }
}

@Composable
private fun PasteCurveDialog(title: String, onDismiss: () -> Unit, onPaste: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title, style = Type.title) },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                label = { Text("frequency, dB per line") },
                textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 12.sp),
                minLines = 6,
                maxLines = 12,
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = { TextButton(onClick = { onPaste(text) }, enabled = text.isNotBlank()) { Text("Use") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

private fun curveFile(context: Context): File =
    File(File(context.cacheDir, "curve-import").apply { mkdirs() }, "curve.txt")

private fun copyCurve(context: Context, uri: Uri): File {
    val bytes = context.contentResolver.openInputStream(uri)?.use { input ->
        val data = input.readNBytes(MAX_CURVE_BYTES + 1)
        require(data.size <= MAX_CURVE_BYTES) { "the file is larger than 1 MB" }
        data
    } ?: error("the file could not be opened")
    return curveFile(context).apply { writeBytes(bytes) }
}

private fun writeCurve(context: Context, text: String): File {
    val bytes = text.toByteArray()
    require(bytes.size <= MAX_CURVE_BYTES) { "the text is longer than 1 MB" }
    return curveFile(context).apply { writeBytes(bytes) }
}

// As massiveeq-core reads curves (MAX_PROFILE_BYTES).
private const val MAX_CURVE_BYTES = 1024 * 1024
