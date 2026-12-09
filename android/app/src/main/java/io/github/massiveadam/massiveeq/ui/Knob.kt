package io.github.massiveadam.massiveeq.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.cos
import kotlin.math.sin

/**
 * A rotary control like the desktop's: drag up/down to turn, double-tap to
 * reset, tap the value to type an exact one. [position] maps the value to
 * 0..1 and [fromPosition] back, so frequency and Q can turn logarithmically.
 */
@Composable
fun Knob(
    value: Double,
    label: String,
    display: String,
    position: (Double) -> Double,
    fromPosition: (Double) -> Double,
    onChange: (Double) -> Unit,
    modifier: Modifier = Modifier,
    resetTo: Double? = null,
    onGestureStart: () -> Unit = {},
    onGestureEnd: () -> Unit = {},
    parse: (String) -> Double? = { it.trim().toDoubleOrNull() },
    size: Dp = 44.dp,
    bipolar: Boolean = false,
    color: androidx.compose.ui.graphics.Color = Palette.text,
    compact: Boolean = false,
) {
    val current by rememberUpdatedState(value)
    var dragPosition by remember { mutableFloatStateOf(0f) }
    var editing by remember { mutableStateOf(false) }
    val dial: @Composable () -> Unit = {
        Canvas(
            Modifier
                .size(size)
                .pointerInput(Unit) {
                    detectTapGestures(onDoubleTap = { resetTo?.let { onGestureStart(); onChange(it); onGestureEnd() } })
                }
                .pointerInput(Unit) {
                    detectDragGestures(
                        onDragStart = {
                            dragPosition = position(current).toFloat()
                            onGestureStart()
                        },
                        onDragEnd = onGestureEnd,
                        onDragCancel = onGestureEnd,
                    ) { change, amount ->
                        change.consume()
                        // A full turn over 200 dp; sideways counts too.
                        dragPosition = (dragPosition + (amount.x - amount.y) / (200.dp.toPx())).coerceIn(0f, 1f)
                        onChange(fromPosition(dragPosition.toDouble()))
                    }
                },
        ) {
            val stroke = 3.dp.toPx()
            val inset = stroke / 2 + 1.dp.toPx()
            val arcSize = Size(this.size.width - inset * 2, this.size.height - inset * 2)
            val start = 135f
            val sweep = 270f
            drawArc(Palette.border, start, sweep, false, Offset(inset, inset), arcSize, style = Stroke(stroke, cap = StrokeCap.Round))
            val p = position(value).toFloat().coerceIn(0f, 1f)
            val from = if (bipolar) 0.5f else 0f
            val a = start + sweep * minOf(from, p)
            val b = sweep * kotlin.math.abs(p - from)
            if (b > 0.5f) {
                drawArc(color, a, b, false, Offset(inset, inset), arcSize, style = Stroke(stroke, cap = StrokeCap.Round))
            }
            val angle = Math.toRadians((start + sweep * p).toDouble())
            val r = this.size.minDimension / 2 - inset * 2.2f
            val c = center
            drawLine(
                Palette.text,
                c + Offset((cos(angle) * r * 0.35).toFloat(), (sin(angle) * r * 0.35).toFloat()),
                c + Offset((cos(angle) * r).toFloat(), (sin(angle) * r).toFloat()),
                strokeWidth = 2.dp.toPx(),
                cap = StrokeCap.Round,
            )
        }
    }
    val editValue = Modifier.clickable { editing = true }
    val valueStyle = Type.interfaceLabel.copy(color = Palette.text, letterSpacing = 0.sp)
    val labelStyle = Type.interfaceLabel.copy(color = Palette.muted, fontSize = 10.sp)
    if (compact) {
        Row(
            modifier = modifier,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            dial()
            Column {
                Text(label, style = labelStyle.copy(fontSize = 9.sp), maxLines = 1)
                Text(display, style = valueStyle.copy(fontSize = 11.sp), maxLines = 1, modifier = editValue)
            }
        }
    } else {
        Column(
            modifier = modifier,
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            dial()
            Text(display, style = valueStyle, maxLines = 1, modifier = editValue)
            Text(label, style = labelStyle, maxLines = 1)
        }
    }
    if (editing) {
        ValueDialog(
            title = label,
            initial = display.filter { it.isDigit() || it == '.' || it == '-' || it == '+' || it == 'k' },
            parse = parse,
            onDismiss = { editing = false },
            onConfirm = {
                onGestureStart()
                onChange(it)
                onGestureEnd()
                editing = false
            },
        )
    }
}

@Composable
fun ValueDialog(
    title: String,
    initial: String,
    parse: (String) -> Double?,
    onDismiss: () -> Unit,
    onConfirm: (Double) -> Unit,
) {
    var text by remember { mutableStateOf(initial) }
    val parsed = parse(text)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title, style = Type.title) },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                singleLine = true,
                isError = parsed == null,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            )
        },
        confirmButton = { TextButton(onClick = { parsed?.let(onConfirm) }, enabled = parsed != null) { Text("Set") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
