package io.github.massiveadam.massiveeq.ui

import java.util.Locale
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.ChannelSelection
import io.github.massiveadam.massiveeq.CurveOverlay
import io.github.massiveadam.massiveeq.CurvePoint
import io.github.massiveadam.massiveeq.Filter
import io.github.massiveadam.massiveeq.ProfileAnalysis
import kotlin.math.abs
import kotlin.math.ln
import kotlin.math.log10
import kotlin.math.pow

private const val MIN_HZ = 20.0
private const val MAX_HZ = 20000.0
const val GRAPH_DB = 20.0

fun freqToX(frequency: Double, width: Float): Float =
    (log10(frequency / MIN_HZ) / log10(MAX_HZ / MIN_HZ) * width).toFloat()

fun xToFreq(x: Float, width: Float): Double =
    MIN_HZ * (MAX_HZ / MIN_HZ).pow((x / width).toDouble().coerceIn(0.0, 1.0))

fun dbToY(db: Double, height: Float): Float = ((GRAPH_DB - db) / (2 * GRAPH_DB) * height).toFloat()

fun yToDb(y: Float, height: Float): Double = GRAPH_DB - (y / height) * 2 * GRAPH_DB

/**
 * Where a band's handle sits: on the response curve at its frequency, so a
 * band inside another band's cut sits in the cut rather than floating above it.
 * Before the first analysis arrives it falls back to the band's own gain.
 */
private fun Filter.handlePosition(width: Float, height: Float, analysis: ProfileAnalysis?): Offset =
    Offset(freqToX(frequency, width), dbToY(curveAt(analysis) ?: if (kind.hasGain) gainDb else 0.0, height))

/** The drawn response at this band's frequency, on the band's own channel. */
private fun Filter.curveAt(analysis: ProfileAnalysis?): Double? {
    analysis ?: return null
    val left = analysis.left.response.interpolate(frequency) ?: return null
    val right = analysis.right.response.interpolate(frequency) ?: return null
    return when (channels) {
        ChannelSelection.Left -> left
        ChannelSelection.Right -> right
        ChannelSelection.All -> (left + right) / 2
    }
}

private fun List<io.github.massiveadam.massiveeq.ResponsePoint>.interpolate(frequency: Double): Double? {
    if (isEmpty()) return null
    val i = binarySearchBy(frequency) { it.frequency }.let { if (it < 0) -it - 1 else it }
    if (i == size) return last().gainDb
    if (i <= 0) return (if (i == 0) first() else last()).gainDb
    val a = this[i - 1]
    val b = this[i]
    val t = ln(frequency / a.frequency) / ln(b.frequency / a.frequency)
    return a.gainDb + (b.gainDb - a.gainDb) * t
}

interface GraphCallbacks {
    fun select(index: Int?)
    fun dragStart(index: Int)
    fun drag(index: Int, frequency: Double, gainDb: Double)
    fun dragEnd()
    fun pinch(index: Int, factor: Double)
    fun add(frequency: Double, gainDb: Double)
    /** Double-tap on a band: back to 0 dB. */
    fun resetGain(index: Int)
}

/**
 * The response graph shows enabled bands as faint dots until selected.
 * Drag a band to move it, pinch to change its Q, double-tap it to return it to 0 dB, or double-tap
 * empty space to add a band.
 */
@Composable
fun ResponseGraph(
    filters: List<Filter>,
    analysis: ProfileAnalysis?,
    selected: Int?,
    callbacks: GraphCallbacks,
    modifier: Modifier = Modifier,
    /** Measurement, target and predicted traces, drawn under the EQ curve. */
    overlay: CurveOverlay? = null,
    /** The listening tone's frequency, marked with a line; brighter while it plays. */
    marker: Pair<Double, Boolean>? = null,
) {
    val measurer = rememberTextMeasurer()
    val currentFilters by rememberUpdatedState(filters)
    val currentSelected by rememberUpdatedState(selected)
    val currentAnalysis by rememberUpdatedState(analysis)
    // The band under the finger while dragging or pinching, so the graph can
    // show guides and a readout the finger doesn't cover.
    var active by remember { mutableStateOf<Int?>(null) }
    val cb by rememberUpdatedState(callbacks)

    val grid = remember(measurer) {
        Modifier.drawWithCache {
            val layer = obtainGraphicsLayer()
            layer.record { drawGrid(measurer) }
            onDrawBehind { drawLayer(layer) }
        }
    }
    val traces = remember(overlay, marker, analysis) {
        Modifier.drawWithCache {
            val layer = obtainGraphicsLayer()
            layer.record {
                overlay?.let { drawOverlay(it) }
                marker?.let { (frequency, playing) ->
                    val x = freqToX(frequency, size.width)
                    drawLine(
                        Palette.accent.copy(alpha = if (playing) 0.9f else 0.4f),
                        Offset(x, 0f),
                        Offset(x, size.height),
                        1.5.dp.toPx(),
                    )
                }
                analysis?.let { a ->
                    val left = a.left.response.map { it.frequency to it.gainDb }
                    val right = a.right.response.map { it.frequency to it.gainDb }
                    val differs = a.left.response.zip(a.right.response).any { (l, r) -> abs(l.gainDb - r.gainDb) > 0.05 }
                    drawFill(left.zip(right) { l, r -> l.first to (l.second + r.second) / 2 })
                    if (differs) {
                        drawResponse(left, Palette.blue)
                        drawResponse(right, Palette.red)
                    } else {
                        drawResponse(left, Palette.text)
                    }
                }
            }
            onDrawBehind { drawLayer(layer) }
        }
    }
    Canvas(
        modifier.then(grid).then(traces).pointerInput(Unit) {
            val hitRadius = 28.dp.toPx()
            var lastTapTime = 0L
            var lastTapPos = Offset.Zero
            var lastTapBand: Int? = null
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val w = size.width.toFloat()
                val h = size.height.toFloat()
                val selectedAtDown = currentSelected
                val analysisAtDown = currentAnalysis
                val hit = currentFilters.withIndex()
                    .filter { (_, f) -> f.enabled }
                    .map { (i, f) -> i to (f.handlePosition(w, h, analysisAtDown) - down.position).getDistance() }
                    .filter { it.second < hitRadius }
                    .minWithOrNull(compareBy<Pair<Int, Float>> { it.second }.thenBy { it.first != selectedAtDown })
                    ?.first
                var dragging = false
                var pinching = false
                var moved = false
                var lastSpan = 0f
                val start = down.position
                val grab = hit?.let { currentFilters[it].handlePosition(w, h, analysisAtDown) - start } ?: Offset.Zero
                // The handle sits on the curve, not at the band's gain; dragging
                // moves the gain by the same amount the finger moves.
                val curveOffset = hit?.let { i ->
                    val f = currentFilters[i]
                    (f.curveAt(analysisAtDown) ?: f.gainDb) - f.gainDb
                } ?: 0.0
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Main)
                    val pressed = event.changes.filter { it.pressed }
                    if (pressed.isEmpty()) break
                    if (pressed.size >= 2) {
                        val target = currentSelected ?: hit
                        if (target != null) {
                            val span = (pressed[0].position - pressed[1].position).getDistance()
                            if (!pinching) {
                                pinching = true
                                active = target
                                if (dragging) cb.dragEnd()
                                dragging = false
                                cb.dragStart(target)
                            } else if (lastSpan > 0f && span > 0f) {
                                // Spreading the fingers widens the band: lower Q.
                                cb.pinch(target, (lastSpan / span).toDouble())
                            }
                            lastSpan = span
                            event.changes.forEach { it.consume() }
                        }
                        continue
                    }
                    val change = pressed.first()
                    if (!moved && (change.position - start).getDistance() > viewConfiguration.touchSlop) moved = true
                    if (hit != null && moved && !pinching) {
                        if (!dragging) {
                            dragging = true
                            active = hit
                            cb.select(hit)
                            cb.dragStart(hit)
                        }
                        val p = change.position + grab
                        val f = currentFilters.getOrNull(hit) ?: break
                        val gain = if (f.kind.hasGain) (yToDb(p.y.coerceIn(0f, h), h) - curveOffset).coerceIn(-GRAPH_DB, GRAPH_DB) else f.gainDb
                        cb.drag(hit, xToFreq(p.x, w), gain)
                        change.consume()
                    } else if (change.positionChange() != Offset.Zero && hit != null) {
                        change.consume()
                    }
                }
                active = null
                if (dragging || pinching) {
                    cb.dragEnd()
                } else if (!moved) {
                    val now = System.currentTimeMillis()
                    if (hit != null) {
                        cb.select(hit)
                        if (now - lastTapTime < 300 && lastTapBand == hit) {
                            cb.resetGain(hit)
                            lastTapTime = 0L
                            lastTapBand = null
                            return@awaitEachGesture
                        }
                    } else if (now - lastTapTime < 300 && (start - lastTapPos).getDistance() < hitRadius) {
                        cb.add(xToFreq(start.x, w), yToDb(start.y, h).coerceIn(-GRAPH_DB, GRAPH_DB))
                        lastTapTime = 0L
                        return@awaitEachGesture
                    } else {
                        cb.select(null)
                    }
                    lastTapTime = now
                    lastTapPos = start
                    lastTapBand = hit
                }
            }
        },
    ) {
        // Unselected bands are small rings on the curve, hollowed out so the line reads through.
        val ghostStroke = Stroke(1.dp.toPx())
        filters.forEachIndexed { index, filter ->
            if (filter.enabled && index != selected) {
                val center = filter.handlePosition(size.width, size.height, analysis)
                drawCircle(Palette.background, radius = 3.5.dp.toPx(), center = center)
                drawCircle(
                    color = earColor(filter.channels).copy(alpha = 0.8f),
                    radius = 3.5.dp.toPx(),
                    center = center,
                    style = ghostStroke,
                )
            }
        }
        active?.let { i -> filters.getOrNull(i)?.let { drawDragGuides(measurer, it, it.handlePosition(size.width, size.height, analysis)) } }
        if (selected != null) {
            filters.getOrNull(selected)?.takeIf { it.enabled }?.let { filter ->
                drawSelectedHandle(measurer, selected, filter.handlePosition(size.width, size.height, analysis), filter)
            }
        }
    }
}

private val gridFrequencies = listOf(20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000)
private val labelStyle = TextStyle(fontSize = 9.sp, fontWeight = FontWeight.Medium, color = Palette.muted)

private fun DrawScope.drawGrid(measurer: TextMeasurer) {
    val w = size.width
    val h = size.height
    for (db in -20..20 step 5) {
        val y = dbToY(db.toDouble(), h)
        drawLine(if (db == 0) Palette.text.copy(alpha = 0.22f) else Palette.grid.copy(alpha = 0.55f), Offset(0f, y), Offset(w, y), 1.dp.toPx())
        if (db != 20 && db != -20) {
            drawText(measurer, if (db > 0) "+$db" else if (db < 0) "−${-db}" else "0", Offset(4.dp.toPx(), y - 12.dp.toPx()), labelStyle)
        }
    }
    // With large system fonts the labels outgrow the octave spacing; skip any
    // that would run into the one before rather than overprint it.
    var labelEnd = Float.NEGATIVE_INFINITY
    for (f in gridFrequencies) {
        val x = freqToX(f.toDouble(), w)
        drawLine(Palette.grid.copy(alpha = 0.55f), Offset(x, 0f), Offset(x, h), 1.dp.toPx())
        for (i in 0..16) {
            val onLevel = i % 2 == 0
            drawCircle(
                Palette.text.copy(alpha = if (onLevel) 0.42f else 0.16f),
                (if (onLevel) 1.3f else 0.9f).dp.toPx(),
                Offset(x, dbToY(-GRAPH_DB + GRAPH_DB * i / 8.0, h)),
            )
        }
        if (f != 20 && f != 20000) {
            val text = if (f >= 1000) "${f / 1000}k" else "$f"
            val layout = measurer.measure(text, labelStyle)
            val left = x + 2.dp.toPx()
            if (left >= labelEnd) {
                drawText(layout, topLeft = Offset(left, h - 13.dp.toPx()))
                labelEnd = left + layout.size.width + 4.dp.toPx()
            }
        }
    }
}

private fun DrawScope.drawFill(points: List<Pair<Double, Double>>) {
    if (points.isEmpty()) return
    val path = Path()
    points.forEachIndexed { i, (f, db) ->
        val x = freqToX(f, size.width)
        val y = dbToY(db.coerceIn(-GRAPH_DB * 1.5, GRAPH_DB * 1.5), size.height)
        if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    val zero = dbToY(0.0, size.height)
    path.lineTo(freqToX(points.last().first, size.width), zero)
    path.lineTo(freqToX(points.first().first, size.width), zero)
    path.close()
    drawPath(path, Palette.text.copy(alpha = 0.035f))
}

/** The desktop's styles: target dashed, measurement dim, predicted green (blue and red per ear). */
private fun DrawScope.drawOverlay(overlay: CurveOverlay) {
    val target = overlay.target
    if (target.any { it.high - it.low > 0.05 }) {
        val dotted = PathEffect.dashPathEffect(floatArrayOf(1.dp.toPx(), 3.dp.toPx()))
        drawCurve(target.map { it.frequency to it.low }, Palette.text.copy(alpha = 0.5f), 1.2f, dotted, round = true)
        drawCurve(target.map { it.frequency to it.high }, Palette.text.copy(alpha = 0.5f), 1.2f, dotted, round = true)
    } else {
        val dashed = PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 4.dp.toPx()))
        drawCurve(target.map { it.frequency to it.low }, Palette.text.copy(alpha = 0.55f), 1.2f, dashed)
    }
    val perEar = differs(overlay.measurementLeft, overlay.measurementRight)
    if (perEar) {
        drawCurve(overlay.measurementLeft.middle(), Palette.blue.copy(alpha = 0.45f), 1.2f)
        drawCurve(overlay.measurementRight.middle(), Palette.red.copy(alpha = 0.45f), 1.2f)
    } else {
        drawCurve(overlay.measurementLeft.middle(), Palette.muted.copy(alpha = 0.85f), 1.2f)
    }
    if (perEar || differs(overlay.correctedLeft, overlay.correctedRight)) {
        drawCurve(overlay.correctedLeft.middle(), Palette.blue.copy(alpha = 0.95f), 2f)
        drawCurve(overlay.correctedRight.middle(), Palette.red.copy(alpha = 0.95f), 2f)
    } else {
        drawCurve(overlay.correctedLeft.middle(), Palette.green.copy(alpha = 0.95f), 2f)
    }
}

private fun List<CurvePoint>.middle() = map { it.frequency to (it.low + it.high) / 2 }

/** Whether the right ear has its own trace that differs; it is empty when both ears share one. */
private fun differs(left: List<CurvePoint>, right: List<CurvePoint>) =
    right.isNotEmpty() &&
        (left.size != right.size || left.zip(right).any { (l, r) -> abs(l.low - r.low) > 0.05 || abs(l.high - r.high) > 0.05 })

private fun DrawScope.drawCurve(
    points: List<Pair<Double, Double>>,
    color: Color,
    widthDp: Float,
    effect: PathEffect? = null,
    round: Boolean = false,
) {
    if (points.isEmpty()) return
    val path = Path()
    points.forEachIndexed { i, (f, db) ->
        val x = freqToX(f, size.width)
        val y = dbToY(db.coerceIn(-GRAPH_DB * 1.5, GRAPH_DB * 1.5), size.height)
        if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    drawPath(
        path,
        color,
        style = Stroke(widthDp.dp.toPx(), cap = if (round) StrokeCap.Round else StrokeCap.Butt, pathEffect = effect),
    )
}

private fun DrawScope.drawResponse(points: List<Pair<Double, Double>>, color: Color) {
    if (points.isEmpty()) return
    val path = Path()
    points.forEachIndexed { i, (f, db) ->
        val x = freqToX(f, size.width)
        val y = dbToY(db.coerceIn(-GRAPH_DB * 1.5, GRAPH_DB * 1.5), size.height)
        if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    drawPath(path, color, style = Stroke(2.dp.toPx()))
}

/**
 * While a band moves: crosshair guides through its handle, a ring wide enough
 * to show around a fingertip, and its values above the finger.
 */
private fun DrawScope.drawDragGuides(measurer: TextMeasurer, filter: Filter, center: Offset) {
    val ink = earColor(filter.channels)
    val guide = ink.copy(alpha = 0.35f)
    drawLine(guide, Offset(center.x, 0f), Offset(center.x, size.height), 1.dp.toPx())
    drawLine(guide, Offset(0f, center.y), Offset(size.width, center.y), 1.dp.toPx())
    drawCircle(ink.copy(alpha = 0.18f), radius = 22.dp.toPx(), center = center)
    drawCircle(ink, radius = 22.dp.toPx(), center = center, style = Stroke(1.dp.toPx()))

    val text = buildString {
        append("${formatFrequency(filter.frequency)} Hz")
        if (filter.kind.hasGain) append("  ${formatDb(filter.gainDb)} dB")
        append("  Q ${String.format(Locale.ROOT, "%.2f", filter.q)}")
    }
    val label = measurer.measure(text, Type.label.copy(color = Palette.text, fontSize = 11.sp))
    val padX = 8.dp.toPx()
    val padY = 5.dp.toPx()
    val boxW = label.size.width + padX * 2
    val boxH = label.size.height + padY * 2
    val gap = 30.dp.toPx()
    val left = (center.x - boxW / 2).coerceIn(0f, size.width - boxW)
    // Above the handle, where the finger isn't; below it when there's no room.
    val top = if (center.y - gap - boxH >= 0f) center.y - gap - boxH else center.y + gap
    drawRoundRect(
        Palette.raised,
        topLeft = Offset(left, top),
        size = androidx.compose.ui.geometry.Size(boxW, boxH),
        cornerRadius = androidx.compose.ui.geometry.CornerRadius(boxH / 2),
    )
    drawRoundRect(
        Palette.border,
        topLeft = Offset(left, top),
        size = androidx.compose.ui.geometry.Size(boxW, boxH),
        cornerRadius = androidx.compose.ui.geometry.CornerRadius(boxH / 2),
        style = Stroke(1.dp.toPx()),
    )
    drawText(label, topLeft = Offset(left + padX, top + padY))
}

private fun DrawScope.drawSelectedHandle(measurer: TextMeasurer, index: Int, center: Offset, filter: Filter) {
    drawCircle(earColor(filter.channels), radius = 9.5.dp.toPx(), center = center)
    val style = TextStyle(fontSize = 9.sp, fontWeight = FontWeight.SemiBold, color = Palette.background)
    val label = measurer.measure("${index + 1}", style)
    drawText(label, topLeft = center - Offset(label.size.width / 2f, label.size.height / 2f))
}

/** Q change for a pinch: keep it within the editor's range. */
fun pinchedQ(q: Double, factor: Double): Double = (q * factor).coerceIn(0.1, 20.0)

private val trailingZeros = Regex("\\.?0+k$")

fun formatFrequency(hz: Double): String =
    if (hz >= 1000) String.format(Locale.ROOT, "%.2fk", hz / 1000).replace(trailingZeros, "k") else String.format(Locale.ROOT, "%.0f", hz)

fun formatDb(db: Double): String = String.format(Locale.ROOT, "%+.1f", db)

fun logPosition(value: Double, min: Double, max: Double): Double = ln(value / min) / ln(max / min)

fun fromLogPosition(position: Double, min: Double, max: Double): Double = min * (max / min).pow(position)
