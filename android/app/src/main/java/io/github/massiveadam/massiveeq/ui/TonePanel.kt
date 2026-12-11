package io.github.massiveadam.massiveeq.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import io.github.massiveadam.massiveeq.ChannelSelection
import kotlinx.coroutines.delay
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ln
import kotlin.math.log2
import kotlin.math.pow

/** Quietest and loudest tone levels in dBFS, as the shared tone generator allows. */
private const val MIN_LEVEL_DB = -60.0
private const val MAX_LEVEL_DB = -12.0
/** A sweep crosses 20 Hz to 20 kHz in this long, the desktop's default. */
private const val SWEEP_SECONDS = 30.0
/** The engine stops a tone not renewed within five seconds; renew well inside that. */
private const val RENEW_MILLIS = 2_000L
/** Boosts from the panel stop here; the desktop stops at +3 dB. */
private const val BOOST_CAP_DB = 10.0

/** Frequency at a 0–1 position on the log 20 Hz–20 kHz scale. */
internal fun toneFrequency(position: Double): Double = 20.0 * 1000.0.pow(position.coerceIn(0.0, 1.0))

internal fun tonePosition(frequency: Double): Double = (ln(frequency / 20.0) / ln(1000.0)).coerceIn(0.0, 1.0)

/** A new band's Q at [frequency], as the core's editing::tone_fix::q_at. */
internal fun defaultToneQ(frequency: Double): Double {
    val anchors = listOf(300.0 to 1.4, 1_000.0 to 2.0, 3_000.0 to 2.0, 6_000.0 to 4.3)
    if (frequency <= anchors.first().first) return anchors.first().second
    if (frequency >= anchors.last().first) return anchors.last().second
    val (a, b) = anchors.zipWithNext().first { frequency <= it.second.first }
    val amount = ln(frequency / a.first) / ln(b.first / a.first)
    return a.second + amount * (b.second - a.second)
}

/** The tone panel's settings, kept while the editor is open. */
@Stable
class ToneState {
    var playing by mutableStateOf(false)
    /** 0–1 along the log frequency scale. */
    var position by mutableDoubleStateOf(tonePosition(1_000.0))
    var ears by mutableStateOf(ChannelSelection.All)
    var levelDb by mutableDoubleStateOf(-30.0)
    /** A running sweep: where it started, when (frame nanos, 0 until the first frame) and its id. */
    var sweep by mutableStateOf<Sweep?>(null)
    var sweepId = 0
    /** The width for the next press, or null for the frequency's default. */
    var q by mutableStateOf<Double?>(null)
    /** The band the last press added or adjusted, and where. */
    var lastBand by mutableStateOf<Pair<Int, Double>?>(null)
    /** Where a boost last stopped at the limit. */
    var cappedAt by mutableStateOf<Double?>(null)

    data class Sweep(val start: Double, val startedNanos: Long, val id: Int)

    /** The tone's frequency to three figures, as the editor shows band frequencies. */
    val frequency: Double
        get() {
            val exact = toneFrequency(position)
            val step = 10.0.pow(kotlin.math.floor(kotlin.math.log10(exact)) - 2)
            return Math.round(exact / step) * step
        }

    /** Stops a sweep where it is now. */
    fun hold() {
        sweep = null
    }

    fun startSweep() {
        if (position >= 0.999) position = 0.0
        sweepId += 1
        sweep = Sweep(position, 0L, sweepId)
    }

    /** ToneSettings JSON for the engine (crates/massiveeq-dsp/src/tone.rs). */
    fun settings(): String = buildJsonObject {
        put("signal", "sine")
        put("band", "full")
        put(
            "ears",
            when (ears) {
                ChannelSelection.Left -> "left"
                ChannelSelection.Right -> "right"
                ChannelSelection.All -> "both"
            },
        )
        val sweep = sweep
        put("frequency", toneFrequency(sweep?.start ?: position))
        put("level_db", levelDb)
        if (sweep != null) {
            putJsonObject("sweep") {
                put("start", toneFrequency(sweep.start))
                put("octaves_per_second", log2(1000.0) / SWEEP_SECONDS)
                put("id", sweep.id)
            }
        }
    }.toString()
}

/**
 * A sine tone through the EQ, for finding peaks and dips by ear, with the
 * desktop's one-press corrections at the tone's frequency. [blocked] says why
 * the tone can't play here, or is null when it can.
 */
@Composable
fun TonePanel(model: EditorModel, tone: ToneState, blocked: String?, modifier: Modifier = Modifier) {
    val ready = blocked == null
    LaunchedEffect(ready) { if (!ready) tone.playing = false }

    // The sweep runs in the engine; follow it here for the slider and marker.
    LaunchedEffect(tone.sweep?.id) {
        val sweep = tone.sweep ?: return@LaunchedEffect
        var started = 0L
        while (tone.sweep?.id == sweep.id) {
            withFrameNanos { now ->
                if (started == 0L) started = now
                val position = sweep.start + (now - started) / 1e9 / SWEEP_SECONDS
                if (position >= 1.0) {
                    tone.position = 1.0
                    tone.sweep = null
                } else {
                    tone.position = position
                }
            }
        }
    }

    // Send the settings on every change, and renew them while playing. A
    // running sweep is left to the engine, so its frames don't resend.
    val settings = if (tone.playing) tone.settings() else null
    LaunchedEffect(settings) {
        if (settings == null) {
            model.tone(null)
            return@LaunchedEffect
        }
        while (true) {
            model.tone(settings)
            delay(RENEW_MILLIS)
        }
    }
    // Leaving the app or the panel stops the tone.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val currentTone by rememberUpdatedState(tone)
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) currentTone.playing = false
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            currentTone.playing = false
            currentTone.hold()
            model.tone(null)
        }
    }

    val frequency = tone.frequency
    Column(
        modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = Gutter),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Pill(if (tone.playing) "STOP" else "PLAY", active = tone.playing, enabled = ready) {
                tone.playing = !tone.playing
            }
            Pill("SWEEP", active = tone.sweep != null, enabled = ready) {
                if (tone.sweep != null) tone.hold() else tone.startSweep()
            }
            Spacer(Modifier.weight(1f))
            BandChannels(tone.ears, compact = true) { tone.ears = it }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "${formatFrequency(frequency)} Hz",
                style = Type.interfaceLabel.copy(color = Palette.text, fontFeatureSettings = "tnum"),
                maxLines = 1,
                modifier = Modifier.widthIn(min = 76.dp),
            )
            LineSlider(
                value = tone.position,
                onChange = {
                    tone.hold()
                    tone.position = it
                },
                description = "Tone frequency",
                modifier = Modifier.weight(1f),
            )
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                String.format(Locale.ROOT, "%.0f dBFS", tone.levelDb).replace('-', '−'),
                style = Type.interfaceLabel.copy(color = Palette.muted, fontFeatureSettings = "tnum"),
                maxLines = 1,
                modifier = Modifier.widthIn(min = 76.dp),
            )
            LineSlider(
                value = (tone.levelDb - MIN_LEVEL_DB) / (MAX_LEVEL_DB - MIN_LEVEL_DB),
                onChange = { tone.levelDb = Math.round(MIN_LEVEL_DB + it * (MAX_LEVEL_DB - MIN_LEVEL_DB)).toDouble() },
                description = "Tone level",
                modifier = Modifier.weight(1f),
            )
        }
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            listOf(-3.0, -1.0, 1.0, 3.0).forEach { delta ->
                Pill(
                    String.format(Locale.ROOT, "%+.0f", delta).replace('-', '−'),
                    modifier = Modifier.weight(1f).semantics {
                        contentDescription = String.format(Locale.ROOT, "%+.0f dB at the tone", delta)
                    },
                ) {
                    tone.hold()
                    val at = tone.frequency
                    val result = model.toneCorrection(at, tone.ears, delta, tone.q, BOOST_CAP_DB) ?: return@Pill
                    tone.lastBand = result.index?.let { it to at }
                    tone.cappedAt = at.takeIf { result.capped }
                }
            }
            Spacer(Modifier.width(4.dp))
            val q = tone.q ?: defaultToneQ(frequency)
            Knob(
                value = q,
                label = "WIDTH",
                display = if (tone.q == null) "AUTO" else String.format(Locale.ROOT, "Q %.1f", q),
                position = { ln(it / 0.5) / ln(20.0) },
                fromPosition = { Math.round(0.5 * 20.0.pow(it) * 10) / 10.0 },
                onChange = { value ->
                    if (value < 0) {
                        tone.q = null
                        return@Knob
                    }
                    tone.q = value
                    // The band just pressed follows, while the tone is still on it.
                    tone.lastBand?.let { (index, at) ->
                        if (abs(log2(at / tone.frequency)) < 1.0 / 48.0) {
                            model.updateBand(index) { it.copy(q = value, bandwidth = null) }
                        }
                    }
                },
                resetTo = -1.0,
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                parse = { it.trim().removePrefix("Q").trim().toDoubleOrNull()?.takeIf { v -> v in 0.5..10.0 } },
                size = 40.dp,
                compact = true,
            )
        }
        val capped = tone.cappedAt?.let { abs(log2(it / frequency)) < 1.0 / 48.0 } == true
        Text(
            when {
                blocked != null -> blocked
                capped -> "BOOST LIMIT +${BOOST_CAP_DB.toInt()} dB REACHED AT ${formatFrequency(frequency)} Hz"
                else -> "PRESS TO CUT OR BOOST AT ${formatFrequency(frequency)} Hz"
            },
            style = Type.label.copy(color = if (blocked != null || capped) Palette.red else Palette.muted),
            textAlign = TextAlign.Start,
            modifier = Modifier.padding(top = 2.dp, bottom = 8.dp),
        )
    }
}

/** A thin line with a round thumb, like the desktop's scales; [value] runs 0–1. */
@Composable
private fun LineSlider(value: Double, onChange: (Double) -> Unit, description: String, modifier: Modifier = Modifier) {
    val change by rememberUpdatedState(onChange)
    val thumb = 8.dp
    fun at(x: Float, width: Int, inset: Float) = ((x - inset) / (width - 2 * inset)).toDouble().coerceIn(0.0, 1.0)
    androidx.compose.foundation.Canvas(
        modifier
            .height(44.dp)
            .semantics {
                contentDescription = description
                progressBarRangeInfo = androidx.compose.ui.semantics.ProgressBarRangeInfo(value.toFloat(), 0f..1f)
                setProgress { target -> change(target.toDouble().coerceIn(0.0, 1.0)); true }
            }
            .pointerInput(Unit) {
                val inset = thumb.toPx()
                detectTapGestures { change(at(it.x, size.width, inset)) }
            }
            .pointerInput(Unit) {
                val inset = thumb.toPx()
                detectHorizontalDragGestures { pointer, _ ->
                    pointer.consume()
                    change(at(pointer.position.x, size.width, inset))
                }
            },
    ) {
        val inset = thumb.toPx()
        val y = size.height / 2
        val x = inset + (size.width - 2 * inset) * value.toFloat().coerceIn(0f, 1f)
        val stroke = 2.dp.toPx()
        drawLine(Palette.border, Offset(inset, y), Offset(size.width - inset, y), stroke, StrokeCap.Round)
        drawLine(Palette.text, Offset(inset, y), Offset(x, y), stroke, StrokeCap.Round)
        drawCircle(Palette.text, radius = inset, center = Offset(x, y))
    }
}
