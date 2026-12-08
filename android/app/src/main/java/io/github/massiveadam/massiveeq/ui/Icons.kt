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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

enum class Glyph { Graph, Text, Undo, Redo, Delete, Eq, Library, Outputs, Settings, Menu }

/** A bare glyph, for tabs. */
@Composable
fun GlyphIcon(glyph: Glyph, color: Color, size: androidx.compose.ui.unit.Dp = 20.dp) {
    Canvas(Modifier.size(size)) { draw(glyph, color) }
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

private fun DrawScope.draw(glyph: Glyph, color: Color) {
    val w = size.width
    val h = size.height
    val stroke = Stroke(1.6.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
    when (glyph) {
        Glyph.Graph -> {
            val path = Path().apply {
                moveTo(0f, h * 0.65f)
                cubicTo(w * 0.25f, h * 0.65f, w * 0.3f, h * 0.15f, w * 0.5f, h * 0.15f)
                cubicTo(w * 0.7f, h * 0.15f, w * 0.75f, h * 0.85f, w, h * 0.85f)
            }
            drawPath(path, color, style = stroke)
        }
        Glyph.Text -> {
            // A page of text, so it never reads as the ☰ menu.
            drawRoundRect(
                color, Offset(w * 0.14f, 0f), androidx.compose.ui.geometry.Size(w * 0.72f, h),
                androidx.compose.ui.geometry.CornerRadius(w * 0.1f), style = stroke,
            )
            listOf(0.28f to 0.66f, 0.5f to 0.6f, 0.72f to 0.5f).forEach { (y, end) ->
                drawLine(color, Offset(w * 0.34f, h * y), Offset(w * end, h * y), stroke.width, StrokeCap.Round)
            }
        }
        Glyph.Menu -> {
            listOf(0.2f, 0.5f, 0.8f).forEach { y ->
                drawLine(color, Offset(w * 0.05f, h * y), Offset(w * 0.95f, h * y), stroke.width, StrokeCap.Round)
            }
        }
        Glyph.Eq -> {
            // Three faders at different heights.
            listOf(0.2f to 0.62f, 0.5f to 0.3f, 0.8f to 0.52f).forEach { (x, knob) ->
                drawLine(color, Offset(w * x, h * 0.05f), Offset(w * x, h * 0.95f), stroke.width, StrokeCap.Round)
                drawCircle(Palette.background, w * 0.12f, Offset(w * x, h * knob))
                drawCircle(color, w * 0.12f, Offset(w * x, h * knob), style = stroke)
            }
        }
        Glyph.Library -> {
            // A stack of profiles.
            val r = androidx.compose.ui.geometry.CornerRadius(w * 0.08f)
            drawRoundRect(color, Offset(w * 0.05f, h * 0.38f), androidx.compose.ui.geometry.Size(w * 0.9f, h * 0.57f), r, style = stroke)
            drawLine(color, Offset(w * 0.15f, h * 0.22f), Offset(w * 0.85f, h * 0.22f), stroke.width, StrokeCap.Round)
            drawLine(color, Offset(w * 0.27f, h * 0.06f), Offset(w * 0.73f, h * 0.06f), stroke.width, StrokeCap.Round)
        }
        Glyph.Outputs -> {
            // Headphones.
            drawArc(color, 180f, 180f, false, Offset(w * 0.08f, h * 0.08f), androidx.compose.ui.geometry.Size(w * 0.84f, h * 0.84f), style = stroke)
            val cup = androidx.compose.ui.geometry.Size(w * 0.2f, h * 0.38f)
            val r = androidx.compose.ui.geometry.CornerRadius(w * 0.07f)
            drawRoundRect(color, Offset(w * 0.06f, h * 0.55f), cup, r)
            drawRoundRect(color, Offset(w * 0.74f, h * 0.55f), cup, r)
        }
        Glyph.Settings -> {
            // A gear: eight teeth around a ring.
            val c = Offset(w / 2, h / 2)
            for (i in 0 until 8) {
                val a = Math.toRadians(i * 45.0)
                val inner = w * 0.32f
                val outer = w * 0.47f
                drawLine(
                    color,
                    Offset(c.x + inner * kotlin.math.cos(a).toFloat(), c.y + inner * kotlin.math.sin(a).toFloat()),
                    Offset(c.x + outer * kotlin.math.cos(a).toFloat(), c.y + outer * kotlin.math.sin(a).toFloat()),
                    stroke.width * 1.6f,
                    StrokeCap.Round,
                )
            }
            drawCircle(color, w * 0.32f, c, style = stroke)
            drawCircle(color, w * 0.12f, c, style = stroke)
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
        Glyph.Undo, Glyph.Redo -> {
            val flip = glyph == Glyph.Redo
            fun x(v: Float) = if (flip) w - v else v
            val path = Path().apply {
                moveTo(x(w * 0.15f), h * 0.4f)
                lineTo(x(w * 0.65f), h * 0.4f)
                cubicTo(x(w * 0.95f), h * 0.4f, x(w * 0.95f), h * 0.85f, x(w * 0.65f), h * 0.85f)
                lineTo(x(w * 0.35f), h * 0.85f)
            }
            drawPath(path, color, style = stroke)
            val head = Path().apply {
                moveTo(x(w * 0.35f), h * 0.18f)
                lineTo(x(w * 0.12f), h * 0.4f)
                lineTo(x(w * 0.35f), h * 0.62f)
            }
            drawPath(head, color, style = stroke)
        }
    }
}
