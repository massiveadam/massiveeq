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
    // The gesture handlers live as long as the dial, which Compose reuses when
    // the same panel shows another band; read the latest callbacks so a drag
    // edits the band shown now, not the first one this knob was built for.
    val change by rememberUpdatedState(onChange)
    val toValue by rememberUpdatedState(fromPosition)
    val toPosition by rememberUpdatedState(position)
    val start by rememberUpdatedState(onGestureStart)
    val end by rememberUpdatedState(onGestureEnd)
    val reset by rememberUpdatedState(resetTo)
    var dragPosition by remember { mutableFloatStateOf(0f) }
    var dragging by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }
    val dial: @Composable () -> Unit = {
        Canvas(
            Modifier
                .size(size)
                .pointerInput(Unit) {
                    detectTapGestures(onDoubleTap = { reset?.let { start(); change(it); end() } })
                }
                .pointerInput(Unit) {
                    detectDragGestures(
                        onDragStart = {
                            dragPosition = toPosition(current).toFloat()
                            dragging = true
                            start()
                        },
                        onDragEnd = { dragging = false; end() },
                        onDragCancel = { dragging = false; end() },
                    ) { change, amount ->
                        change.consume()
                        // A full turn over 200 dp; sideways counts too.
                        dragPosition = (dragPosition + (amount.x - amount.y) / (200.dp.toPx())).coerceIn(0f, 1f)
                        change(toValue(dragPosition.toDouble()))
                    }
                },
        ) {
            // A plain cap with a coloured dot for the value, like a hardware
            // encoder; matches the desktop knob.
            val radius = this.size.minDimension / 2 - 1.dp.toPx()
            val c = center
            drawCircle(Palette.text.copy(alpha = 0.06f), radius, c)
            drawCircle(
                Palette.text.copy(alpha = if (dragging) 0.75f else 0.22f),
                radius,
                c,
                style = Stroke(1.dp.toPx()),
            )
            val p = position(value).toFloat().coerceIn(0f, 1f)
            val angle = Math.toRadians((135f + 270f * p).toDouble())
            val dot = maxOf(3.dp.toPx(), radius * 0.13f)
            val reach = radius - dot - maxOf(3.dp.toPx(), radius * 0.12f)
            drawCircle(color, dot, c + Offset((cos(angle) * reach).toFloat(), (sin(angle) * reach).toFloat()))
        }
    }
    val editValue = Modifier.clickable { editing = true }
    val valueStyle = Type.interfaceLabel.copy(color = color, letterSpacing = 0.sp)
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
            initial = display.replace(',', '.').filter { it.isDigit() || it == '.' || it == '-' || it == '+' || it == 'k' },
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
    // Some keyboards type a decimal comma; read it as a point.
    val parsed = parse(text.replace(',', '.'))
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
