package io.github.massiveadam.massiveeq.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

enum class Glyph { Delete, Eq, Library, Outputs, Settings, Menu }

/** A bare glyph, for tabs. */
@Composable
fun GlyphIcon(glyph: Glyph, color: Color, size: Dp = 20.dp) {
    Canvas(Modifier.size(size)) { draw(glyph, color, lineWidth = 1.25.dp) }
}

@Composable
fun MenuButton(onClick: () -> Unit) {
    Box(
        Modifier
            .size(44.dp)
            .border(1.dp, Palette.border)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "Menu" },
        contentAlignment = Alignment.Center,
    ) {
        GlyphIcon(Glyph.Menu, Palette.text)
    }
}

/** A round outlined icon button, drawn so the app needs no icon font. */
@Composable
fun IconButton(
    glyph: Glyph,
    description: String,
    enabled: Boolean = true,
    size: androidx.compose.ui.unit.Dp = 40.dp,
    onClick: () -> Unit,
) {
    val color = if (enabled) Palette.text else Palette.faint
    Box(
        Modifier
            .size(size)
            .padding(2.dp)
            .clip(CircleShape)
            .border(1.dp, Palette.border, CircleShape)
            .clickable(enabled = enabled, onClick = onClick)
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(if (size < 40.dp) 15.dp else 18.dp)) { draw(glyph, color) }
    }
}

private fun DrawScope.draw(glyph: Glyph, color: Color, lineWidth: Dp = 1.6.dp) {
    val w = size.width
    val h = size.height
    val stroke = Stroke(lineWidth.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
    when (glyph) {
        Glyph.Menu -> {
            listOf(0.25f to 0.85f, 0.5f to 0.85f, 0.75f to 0.62f).forEach { (y, right) ->
                drawLine(color, Offset(w * 0.15f, h * y), Offset(w * right, h * y), stroke.width)
            }
        }
        Glyph.Eq -> {
            val response = Path().apply {
                moveTo(w * 0.1f, h * 0.69f)
                cubicTo(w * 0.3f, h * 0.69f, w * 0.3f, h * 0.25f, w * 0.47f, h * 0.25f)
                cubicTo(w * 0.64f, h * 0.25f, w * 0.62f, h * 0.59f, w * 0.9f, h * 0.59f)
            }
            drawPath(response, color, style = stroke)
            drawLine(color, Offset(w * 0.1f, h * 0.84f), Offset(w * 0.9f, h * 0.84f), stroke.width)
        }
        Glyph.Library -> {
            val back = Path().apply {
                moveTo(w * 0.26f, h * 0.25f)
                lineTo(w * 0.26f, h * 0.13f)
                lineTo(w * 0.86f, h * 0.13f)
                lineTo(w * 0.86f, h * 0.74f)
            }
            drawPath(back, color, style = stroke)
            drawRect(color, Offset(w * 0.13f, h * 0.33f), Size(w * 0.59f, h * 0.55f), style = stroke)
            drawLine(color, Offset(w * 0.25f, h * 0.54f), Offset(w * 0.58f, h * 0.54f), stroke.width)
            drawLine(color, Offset(w * 0.25f, h * 0.69f), Offset(w * 0.48f, h * 0.69f), stroke.width)
        }
        Glyph.Outputs -> {
            val headband = Path().apply {
                moveTo(w * 0.18f, h * 0.56f)
                lineTo(w * 0.18f, h * 0.45f)
                cubicTo(w * 0.18f, h * 0.04f, w * 0.82f, h * 0.04f, w * 0.82f, h * 0.45f)
                lineTo(w * 0.82f, h * 0.56f)
            }
            drawPath(headband, color, style = stroke)
            val cup = Size(w * 0.21f, h * 0.28f)
            drawRect(color, Offset(w * 0.1f, h * 0.56f), cup, style = stroke)
            drawRect(color, Offset(w * 0.69f, h * 0.56f), cup, style = stroke)
        }
        Glyph.Settings -> {
            val knob = Size(w * 0.19f, h * 0.19f)
            listOf(0.33f to 0.28f, 0.68f to 0.55f).forEach { (center, left) ->
                val y = h * center
                val x = w * left
                drawLine(color, Offset(w * 0.1f, y), Offset(x, y), stroke.width)
                drawRect(color, Offset(x, y - knob.height / 2), knob, style = stroke)
                drawLine(color, Offset(x + knob.width, y), Offset(w * 0.9f, y), stroke.width)
            }
        }
        Glyph.Delete -> {
            // A bin: lid, handle, body with two ribs.
            drawLine(color, Offset(w * 0.1f, h * 0.22f), Offset(w * 0.9f, h * 0.22f), stroke.width, StrokeCap.Round)
            drawLine(color, Offset(w * 0.38f, h * 0.08f), Offset(w * 0.62f, h * 0.08f), stroke.width, StrokeCap.Round)
            val body = Path().apply {
                moveTo(w * 0.2f, h * 0.22f)
                lineTo(w * 0.27f, h * 0.95f)
                lineTo(w * 0.73f, h * 0.95f)
                lineTo(w * 0.8f, h * 0.22f)
            }
            drawPath(body, color, style = stroke)
            drawLine(color, Offset(w * 0.42f, h * 0.4f), Offset(w * 0.42f, h * 0.78f), stroke.width, StrokeCap.Round)
            drawLine(color, Offset(w * 0.58f, h * 0.4f), Offset(w * 0.58f, h * 0.78f), stroke.width, StrokeCap.Round)
        }
    }
}
