package io.github.massiveadam.massiveeq.ui

import java.util.Locale
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.ChannelSelection
import io.github.massiveadam.massiveeq.FilterKind
import kotlinx.coroutines.launch

@Composable
fun EditorScreen(
    model: EditorModel,
    modifier: Modifier = Modifier,
    outputLabel: String? = null,
    playingHere: Boolean = true,
    onUseHere: () -> Unit = {},
    onMenu: (() -> Unit)? = null,
    /** Whether the TEXT button shows; text editing is opt-in from Settings. */
    textEditing: Boolean = false,
    /** Why the listening tone can't play now, or null when it can. */
    toneBlocked: String? = null,
) {
    val state by model.state.collectAsState()
    var textMode by remember { mutableStateOf(false) }
    if (!textEditing && textMode) textMode = false
    // Back leaves the text editor for the graph before it leaves the section.
    androidx.activity.compose.BackHandler(enabled = textMode) { textMode = false }
    var renaming by remember { mutableStateOf(false) }

    Column(modifier.fillMaxSize()) {
        // The name sits beside the knobs; with large system fonts there is no
        // room for it there, so the knobs move to a line of their own.
        val nameBlock: @Composable (Modifier) -> Unit = { nameModifier ->
            Column(nameModifier.clickable { renaming = true }, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    state.name.ifEmpty { "—" },
                    style = Type.interfaceTitle.copy(fontSize = 16.sp),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    when {
                        state.error != null -> state.error!!
                        !state.saved -> "EDITING"
                        else -> "SAVED"
                    },
                    style = Type.interfaceLabel.copy(
                        color = if (state.error != null) Palette.error else Palette.muted,
                        fontSize = 9.sp,
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        val knobRow: @Composable () -> Unit = {
            Knob(
                value = state.tone.tiltDbPerOctave,
                label = "TILT",
                display = String.format(Locale.ROOT, "%+.2f", state.tone.tiltDbPerOctave),
                position = { (it + 1.5) / 3 },
                fromPosition = { Math.round((it * 3 - 1.5) * 20) / 20.0 },
                onChange = model::setTilt,
                resetTo = 0.0,
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                parse = { it.trim().toDoubleOrNull()?.takeIf { v -> kotlin.math.abs(v) <= 1.5 } },
                bipolar = true,
                color = Palette.green,
                size = 48.dp,
                compact = true,
            )
            Knob(
                value = state.trimDb,
                label = "OUTPUT",
                display = formatDb(state.trimDb),
                position = { (it + 24) / 48 },
                fromPosition = { round1(it * 48 - 24) },
                onChange = model::setTrim,
                resetTo = 0.0,
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                bipolar = true,
                size = 48.dp,
                compact = true,
            )
        }
        if (crowded()) {
            Column(
                Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    onMenu?.let { MenuButton(onClick = it) }
                    nameBlock(Modifier.weight(1f))
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
                    verticalAlignment = Alignment.CenterVertically,
                ) { knobRow() }
            }
        } else {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                onMenu?.let { MenuButton(onClick = it) }
                nameBlock(Modifier.weight(1f))
                knobRow()
            }
        }

        if (!playingHere && outputLabel != null && state.profileId != null) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "${outputLabel.uppercase()} DOESN'T PLAY THIS PROFILE",
                    style = Type.label,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Spacer(Modifier.width(12.dp))
                // The output is already named on the left; repeating it here
                // made the button so wide the label wrapped a word per line.
                Pill("USE HERE", active = true, onClick = onUseHere)
            }
        }

        if (textMode) {
            TextEditor(model, Modifier.weight(1f), onShowGraph = { textMode = false })
        } else {
            GraphEditor(model, state, Modifier.weight(1f), onShowText = if (textEditing) ({ textMode = true }) else null, toneBlocked = toneBlocked)
        }
    }

    if (renaming) {
        NameDialog(
            title = "Rename profile",
            initial = state.name,
            onDismiss = { renaming = false },
            onConfirm = {
                model.rename(it)
                renaming = false
            },
        )
    }
}

@Composable
private fun GraphEditor(
    model: EditorModel,
    state: EditorState,
    modifier: Modifier,
    onShowText: (() -> Unit)?,
    toneBlocked: String?,
) {
    val filters = state.document.filters
    val callbacks = remember(model) {
        object : GraphCallbacks {
            override fun select(index: Int?) = model.select(index)
            override fun dragStart(index: Int) = model.checkpoint()
            override fun drag(index: Int, frequency: Double, gainDb: Double) =
                model.updateBand(index) { it.copy(frequency = frequency, gainDb = gainDb) }
            override fun dragEnd() = model.checkpoint()
            override fun pinch(index: Int, factor: Double) =
                model.updateBand(index) { it.copy(q = pinchedQ(it.q, factor), bandwidth = null) }
            override fun add(frequency: Double, gainDb: Double) = model.addBand(frequency, gainDb)
            override fun resetGain(index: Int) {
                model.checkpoint()
                model.updateBand(index) { it.copy(gainDb = 0.0) }
                model.checkpoint()
            }
        }
    }
    var impulseOpen by remember { mutableStateOf(false) }
    var curvesOpen by remember { mutableStateOf(false) }
    var toneOpen by remember { mutableStateOf(false) }
    val tone = remember(state.profileId) { ToneState() }
    androidx.activity.compose.BackHandler(enabled = toneOpen) { toneOpen = false }
    val impulse = state.document.convolutions.firstOrNull()
    // Graph, then the selected band's controls in a fixed place, then the band
    // list filling the rest: nothing here scrolls but the list.
    Column(modifier) {
        // Curves and the tone are about what you hear against a target, so
        // they float on the graph; the sound sources stay in the action row.
        Box(Modifier.fillMaxWidth().height(220.dp).padding(horizontal = Gutter)) {
            ResponseGraph(
                filters = filters,
                analysis = state.analysis,
                selected = state.selected,
                callbacks = callbacks,
                overlay = state.overlay?.takeIf { state.curves.any },
                marker = if (toneOpen) tone.frequency to tone.playing else null,
                modifier = Modifier
                    .fillMaxSize()
                    .clip(RoundedCornerShape(8.dp))
                    .background(Palette.background),
            )
            Row(
                Modifier.align(Alignment.TopEnd).padding(6.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Pill("CURVES", active = state.curves.any) { curvesOpen = true }
                Pill("TONE", active = toneOpen) { toneOpen = !toneOpen }
            }
        }
        if (state.curves.any) CurveLegend(state.curves)
        state.analysis?.let { a -> Readout(a, state.document.manualPreamp) }
        if (!toneOpen) BandDock(model, state.selected, filters)
        // History as two small arrows, then adding a band at the far right
        // where the thumb reaches it.
        EditorActions {
            Text(
                "BANDS ${filters.size}",
                style = Type.interfaceLabel.copy(color = Palette.muted),
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
            onShowText?.let { Pill("TEXT", onClick = it) }
            IconAction(Glyph.Undo, "Undo", enabled = state.canUndo, onClick = model::undo)
            IconAction(Glyph.Redo, "Redo", enabled = state.canRedo, onClick = model::redo)
            Pill("IR", active = impulse != null) { impulseOpen = true }
            // The main action, set apart from the sound source beside it.
            Pill("+ BAND", outline = Palette.accent) { model.addBand(1000.0, 0.0) }
        }
        if (toneOpen) {
            TonePanel(model, tone, toneBlocked, Modifier.weight(1f))
        } else {
            BandList(model, filters, state.selected, Modifier.weight(1f))
        }
    }
    if (impulseOpen) {
        ImpulseDialog(model, impulse, onDismiss = { impulseOpen = false })
    }
    if (curvesOpen) {
        CurvesDialog(model, state.curves, onDismiss = { curvesOpen = false })
    }
}

/** What the graph's extra lines are, as on the desktop's legend. */
@Composable
private fun CurveLegend(curves: io.github.massiveadam.massiveeq.CurveOverview) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val style = Type.interfaceLabel.copy(color = Palette.muted, fontSize = 9.sp)
        @Composable
        fun key(label: String, color: Color, dashed: Boolean = false) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                androidx.compose.foundation.Canvas(Modifier.width(14.dp).height(2.dp)) {
                    drawLine(
                        color,
                        androidx.compose.ui.geometry.Offset(0f, size.height / 2),
                        androidx.compose.ui.geometry.Offset(size.width, size.height / 2),
                        strokeWidth = size.height,
                        pathEffect = if (dashed) androidx.compose.ui.graphics.PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx())) else null,
                    )
                }
                Text(label, style = style, maxLines = 1)
            }
        }
        if (curves.measurement) {
            key(if (curves.perEar) "MEASURED L/R" else "MEASURED", Palette.muted)
            key("PREDICTED", Palette.green)
        }
        if (curves.target) key(if (curves.targetRange) "TARGET RANGE" else "TARGET", Palette.text, dashed = true)
    }
}

internal fun earColor(channels: ChannelSelection) = when (channels) {
    ChannelSelection.All -> Palette.text
    ChannelSelection.Left -> Palette.blue
    ChannelSelection.Right -> Palette.red
}

/** Every band as a row, so even 15 or more are easy to scan and pick. */
@Composable
private fun BandList(
    model: EditorModel,
    filters: List<io.github.massiveadam.massiveeq.Filter>,
    selected: Int?,
    modifier: Modifier,
) {
    val list = rememberLazyListState()
    // A band picked on the graph scrolls into view.
    LaunchedEffect(selected) {
        val index = selected ?: return@LaunchedEffect
        val visible = list.layoutInfo.visibleItemsInfo
        if (visible.none { it.index == index && it.offset >= 0 && it.offset + it.size <= list.layoutInfo.viewportEndOffset }) {
            list.animateScrollToItem(index)
        }
    }
    if (filters.isEmpty()) {
        Spacer(modifier)
        return
    }
    LazyColumn(
        modifier.fillMaxWidth(),
        state = list,
        contentPadding = PaddingValues(start = Gutter - 4.dp, end = Gutter - 4.dp, top = 2.dp, bottom = bottomSafePadding()),
    ) {
        itemsIndexed(filters) { i, f -> BandRow(model, i, f, i == selected) }
    }
}

@Composable
private fun BandRow(model: EditorModel, index: Int, filter: io.github.massiveadam.massiveeq.Filter, selected: Boolean) {
    val ear = earColor(filter.channels)
    val ink = if (filter.enabled) Palette.text else Palette.faint
    val number = Type.value.copy(color = ink, textAlign = TextAlign.End)
    Row(
        Modifier
            .fillMaxWidth()
            .height(40.dp)
            .clip(RoundedCornerShape(6.dp))
            .background(if (selected) Palette.raised else Color.Transparent)
            .clickable { model.select(if (selected) null else index) }
            .padding(start = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(24.dp)
                .clip(CircleShape)
                .background(if (selected) ear else Color.Transparent)
                .border(1.4.dp, if (filter.enabled) ear else Palette.faint, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "${index + 1}",
                style = Type.label.copy(
                    color = if (selected) Palette.background else ink,
                    letterSpacing = 0.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
            )
        }
        Text(filter.kind.apo, style = Type.label.copy(color = ink), modifier = Modifier.padding(start = 12.dp).width(36.dp))
        Text("${formatFrequency(filter.frequency)} Hz", style = number, modifier = Modifier.weight(1.2f))
        Text(if (filter.kind.hasGain) "${formatDb(filter.gainDb)} dB" else "—", style = number, modifier = Modifier.weight(1.1f))
        Text("Q ${String.format(Locale.ROOT, "%.2f", filter.q)}", style = number, modifier = Modifier.weight(1f))
        // On/off without opening the band.
        Box(
            Modifier
                .size(40.dp)
                .clickable {
                    model.checkpoint()
                    model.updateBand(index) { it.copy(enabled = !it.enabled) }
                    model.checkpoint()
                }
                .semantics { contentDescription = if (filter.enabled) "Turn band ${index + 1} off" else "Turn band ${index + 1} on" },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .size(12.dp)
                    .clip(CircleShape)
                    .background(if (filter.enabled) Palette.accent else Color.Transparent)
                    .border(1.4.dp, if (filter.enabled) Palette.accent else Palette.faint, CircleShape),
            )
        }
    }
}

/**
 * The selected band's controls, always in the same place under the graph.
 * With nothing selected it keeps its size, so the list never jumps.
 */
@Composable
private fun BandDock(model: EditorModel, selected: Int?, filters: List<io.github.massiveadam.massiveeq.Filter>) {
    val filter = selected?.let { filters.getOrNull(it) }
    Column(Modifier.fillMaxWidth().background(Palette.background)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
        Box(Modifier.fillMaxWidth()) {
            if (filter != null) {
                BandPanel(model, selected!!, filter)
            } else {
                // Measure the panel so selecting a band keeps the editor in place.
                // It's invisible, so it must not take touches: its knobs
                // would edit band 1.
                Box(
                    Modifier
                        .alpha(0f)
                        .clearAndSetSemantics {}
                        .pointerInput(Unit) {
                            awaitPointerEventScope {
                                while (true) {
                                    awaitPointerEvent(androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                                        .changes.forEach { it.consume() }
                                }
                            }
                        },
                ) { BandPanel(model, 0, io.github.massiveadam.massiveeq.Filter()) }
                Box(Modifier.matchParentSize(), contentAlignment = Alignment.Center) {
                    Text("SELECT A BAND TO EDIT IT", style = Type.label)
                }
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
    }
}

/**
 * The desktop's readout: the preamp now playing, then how it was reached.
 * Settings switches between automatic gain and the profile's own preamp.
 *
 * One line where the width allows, first with shorter words, then two lines.
 * The choice assumes the widest numbers, so it holds still during a drag.
 */
@Composable
private fun Readout(a: io.github.massiveadam.massiveeq.ProfileAnalysis, manual: Boolean) {
    val left = a.left.preampDb + a.effectiveGainDb
    val right = a.right.preampDb + a.effectiveGainDb
    val oneValue = kotlin.math.abs(left - right) < 0.01
    val hot = maxOf(a.left.peakDb, a.right.peakDb) + a.effectiveGainDb > -0.995
    fun ReadoutLine.preamp() {
        caption("PREAMP ")
        if (oneValue) {
            value(left, Palette.blue)
        } else {
            caption("L "); value(left, Palette.blue)
            caption(" R "); value(right, Palette.red)
        }
    }
    fun ReadoutLine.source(limited: String, widest: Boolean) {
        if (manual) {
            caption("MANUAL")
            if (hot || widest) flag("  LIMITER MAY ACT")
        } else {
            caption("MATCH "); value(a.matchGainDb, Palette.green)
            caption("  SAFETY "); value(a.safetyAttenuationDb, Palette.text)
            if (a.headroomLimited || widest) flag("  $limited")
        }
    }
    fun line(widest: Boolean = false, build: ReadoutLine.() -> Unit) =
        androidx.compose.ui.text.buildAnnotatedString { ReadoutLine(this, widest).build() }
    fun oneLine(limited: String, widest: Boolean) = line(widest) { preamp(); caption("  "); source(limited, widest) }

    val style = Type.label.copy(letterSpacing = 0.4.sp, fontFeatureSettings = "tnum")
    val measurer = androidx.compose.ui.text.rememberTextMeasurer()
    androidx.compose.foundation.layout.BoxWithConstraints(
        Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 10.dp),
    ) {
        val limited = listOf("HEADROOM LIMITED", "LIMITED").firstOrNull {
            measurer.measure(oneLine(it, widest = true), style, softWrap = false).size.width <= constraints.maxWidth
        }
        if (limited != null) {
            Text(oneLine(limited, widest = false), style = style, maxLines = 1)
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(line { preamp() }, style = style)
                Text(line { source("LIMITED", widest = false) }, style = style)
            }
        }
    }
}

/** Builds readout text; [widest] stands in the widest number for every value, to measure. */
private class ReadoutLine(private val text: androidx.compose.ui.text.AnnotatedString.Builder, private val widest: Boolean) {
    private fun add(t: String, color: Color) = text.withStyle(androidx.compose.ui.text.SpanStyle(color = color)) { append(t) }
    fun caption(t: String) = add(t, Palette.muted)
    fun flag(t: String) = add(t, Palette.red)
    fun value(db: Double, color: Color) = add(if (widest) "-00.00" else String.format(Locale.ROOT, "%+.2f", db), color)
}

@Composable
private fun BandPanel(model: EditorModel, index: Int, filter: io.github.massiveadam.massiveeq.Filter) {
    fun edit(change: (io.github.massiveadam.massiveeq.Filter) -> io.github.massiveadam.massiveeq.Filter) {
        model.checkpoint()
        model.updateBand(index, change)
        model.checkpoint()
    }
    // Which ears sit in the band's header row, saving a row of height; with
    // large system fonts they return to a full-width row of their own.
    val stacked = crowded()
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 2.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("BAND ${index + 1}", style = Type.interfaceLabel.copy(color = Palette.muted), maxLines = 1)
            KindMenu(filter.kind, Modifier.weight(1f)) { kind -> edit { it.copy(kind = kind) } }
            if (!stacked) {
                BandChannels(filter.channels, compact = true) { selection -> edit { it.copy(channels = selection) } }
            }
            Box(
                Modifier
                    .sizeIn(minWidth = 44.dp, minHeight = 44.dp)
                    .toggleable(
                        value = filter.enabled,
                        role = Role.Switch,
                        onValueChange = { enabled -> edit { it.copy(enabled = enabled) } },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    if (filter.enabled) "ON" else "OFF",
                    style = Type.interfaceLabel.copy(color = if (filter.enabled) Palette.text else Palette.muted),
                )
            }
            Box(
                Modifier
                    .size(44.dp)
                    .clickable(role = Role.Button) { model.deleteBand(index) }
                    .semantics { contentDescription = "Delete band ${index + 1}" },
                contentAlignment = Alignment.Center,
            ) {
                GlyphIcon(Glyph.Delete, Palette.text, 14.dp)
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
        Row(Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 12.dp)) {
            Knob(
                value = filter.frequency,
                label = "FREQ",
                color = Palette.blue,
                display = "${formatFrequency(filter.frequency)} Hz",
                position = { logPosition(it, 20.0, 20000.0) },
                fromPosition = { roundFrequency(fromLogPosition(it, 20.0, 20000.0)) },
                onChange = { v -> model.updateBand(index) { it.copy(frequency = v) } },
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                parse = ::parseFrequency,
                size = 64.dp,
                modifier = Modifier.weight(1f),
            )
            Knob(
                value = filter.gainDb,
                label = "GAIN",
                color = Palette.green,
                display = if (filter.kind.hasGain) "${formatDb(filter.gainDb)} dB" else "—",
                position = { (it + 24) / 48 },
                fromPosition = { round1(it * 48 - 24) },
                onChange = { v -> if (filter.kind.hasGain) model.updateBand(index) { it.copy(gainDb = v) } },
                resetTo = 0.0,
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                bipolar = true,
                size = 64.dp,
                modifier = Modifier.weight(1f),
            )
            Knob(
                value = filter.q,
                label = if (filter.bandwidth != null) "Q (BW)" else "Q",
                color = Palette.red,
                display = String.format(Locale.ROOT, "%.2f", filter.q),
                position = { logPosition(it, 0.1, 20.0) },
                fromPosition = { Math.round(fromLogPosition(it, 0.1, 20.0) * 100) / 100.0 },
                onChange = { v -> model.updateBand(index) { it.copy(q = v, bandwidth = null) } },
                resetTo = 0.707,
                onGestureStart = model::checkpoint,
                onGestureEnd = model::checkpoint,
                parse = { it.trim().toDoubleOrNull()?.takeIf { v -> v in 0.1..20.0 } },
                size = 64.dp,
                modifier = Modifier.weight(1f),
            )
        }
        if (stacked) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
            BandChannels(filter.channels, compact = false) { selection -> edit { it.copy(channels = selection) } }
        }
    }
}

@Composable
internal fun BandChannels(selected: ChannelSelection, compact: Boolean, onSelect: (ChannelSelection) -> Unit) {
    val options = listOf(
        ChannelSelection.Left to if (compact) "L" else "LEFT",
        ChannelSelection.All to if (compact) "L+R" else "L + R",
        ChannelSelection.Right to if (compact) "R" else "RIGHT",
    )
    val names = mapOf(ChannelSelection.Left to "Left ear", ChannelSelection.All to "Both ears", ChannelSelection.Right to "Right ear")
    Row(
        (if (compact) Modifier else Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 4.dp))
            .selectableGroup(),
    ) {
        options.forEach { (value, label) ->
            val on = value == selected
            Box(
                (if (compact) Modifier.widthIn(min = 36.dp) else Modifier.weight(1f))
                    .heightIn(min = if (compact) 36.dp else 44.dp)
                    .semantics { contentDescription = names.getValue(value) }
                    .clip(RoundedCornerShape(50))
                    .background(if (on) Palette.raised else Color.Transparent)
                    .border(1.dp, if (on) Palette.border else Color.Transparent, RoundedCornerShape(50))
                    .selectable(selected = on, role = Role.RadioButton) { onSelect(value) }
                    .padding(horizontal = if (compact) 8.dp else 0.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(label, style = Type.interfaceLabel.copy(color = if (on) earColor(value) else Palette.muted), maxLines = 1)
            }
        }
    }
}

@Composable
private fun KindMenu(kind: FilterKind, modifier: Modifier, onSelect: (FilterKind) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        Box(
            Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(role = Role.Button) { open = true },
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(
                "${kind.label.uppercase()} ▾",
                style = Type.interfaceLabel.copy(color = Palette.text),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            FilterKind.entries.forEach { k ->
                DropdownMenuItem(
                    text = { Text("${k.apo}  ${k.label}", style = Type.value) },
                    onClick = {
                        open = false
                        onSelect(k)
                    },
                )
            }
        }
    }
}

@Composable
private fun TextEditor(model: EditorModel, modifier: Modifier, onShowGraph: () -> Unit) {
    val scope = rememberCoroutineScope()
    val state by model.state.collectAsState()
    var text by remember { mutableStateOf<String?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(state.profileId) { text = model.text() }
    Column(modifier) {
        Text(
            "Equalizer APO text. Apply replaces the profile; it is checked first.",
            style = Type.note,
            modifier = Modifier.padding(horizontal = Gutter, vertical = 4.dp),
        )
        OutlinedTextField(
            value = text.orEmpty(),
            onValueChange = { text = it; problem = null },
            textStyle = TextStyle(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, fontSize = 12.sp, color = Palette.text),
            modifier = Modifier.fillMaxWidth().weight(1f).padding(horizontal = Gutter),
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false),
        )
        val warnings = state.document.diagnostics
        if (problem != null || warnings.isNotEmpty()) {
            Text(
                problem ?: warnings.joinToString("\n") { "Line ${it.line}: ${it.message}" },
                style = Type.note.copy(color = if (problem != null) Palette.error else Palette.accentText),
                modifier = Modifier.padding(horizontal = Gutter, vertical = 4.dp),
                maxLines = 6,
            )
        }
        EditorActions {
            EditorAction("REVERT") { scope.launch { text = model.text(); problem = null } }
            EditorAction("APPLY", enabled = text != null, primary = true) {
                val current = text ?: return@EditorAction
                scope.launch {
                    problem = model.applyText(current)
                    if (problem == null) text = model.text()
                }
            }
            Spacer(Modifier.weight(1f))
            EditorAction("GRAPH", onClick = onShowGraph)
        }
    }
}

@Composable
private fun EditorActions(content: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Gutter, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

@Composable
private fun IconAction(glyph: Glyph, description: String, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .size(44.dp)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        GlyphIcon(glyph, if (enabled) Palette.text else Palette.border, 18.dp)
    }
}

@Composable
private fun EditorAction(label: String, enabled: Boolean = true, primary: Boolean = false, onClick: () -> Unit) {
    val filled = primary && enabled
    val color = when {
        filled -> Palette.background
        enabled -> Palette.text
        else -> Palette.muted
    }
    Box(
        Modifier
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(50))
            .background(if (filled) Palette.text else Color.Transparent)
            .border(1.dp, if (enabled) Palette.border else Palette.rule, RoundedCornerShape(50))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            style = Type.interfaceLabel.copy(color = color),
            maxLines = 1,
        )
    }
}

/**
 * True when the screen is narrow for the text size the user chose (large
 * system fonts or display size), so rows should stack instead of squeeze.
 */
@Composable
fun crowded(): Boolean {
    val configuration = androidx.compose.ui.platform.LocalConfiguration.current
    return configuration.screenWidthDp / configuration.fontScale < 260f
}

@Composable
fun Pill(
    label: String,
    modifier: Modifier = Modifier,
    active: Boolean = false,
    enabled: Boolean = true,
    dim: Boolean = false,
    activeColor: Color? = null,
    /** Shown after the label and kept when a long label is cut short, e.g. a menu's ▾. */
    trailing: String? = null,
    /** Border and label colour while inactive, to set a pill apart. */
    outline: Color? = null,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(50)
    val fill = activeColor ?: Palette.accent
    val background = if (active) fill else Palette.raised
    val color = when {
        !enabled -> Palette.border
        active && activeColor != null -> Palette.background
        active -> Palette.onAccent
        dim -> Palette.muted
        outline != null -> outline
        else -> Palette.text
    }
    val style = Type.label.copy(color = color, fontSize = 12.sp)
    Row(
        modifier
            .clip(shape)
            .background(background)
            .border(1.dp, if (active) fill else outline ?: Palette.border, shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, style = style, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        trailing?.let { Text(" $it", style = style, maxLines = 1) }
    }
}

@Composable
fun Section(title: String) {
    Text(title, style = Type.label, modifier = Modifier.padding(start = Gutter, top = 16.dp, bottom = 4.dp))
}

@Composable
fun NameDialog(title: String, initial: String, onDismiss: () -> Unit, onConfirm: (String) -> Unit) {
    var text by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title, style = Type.title) },
        text = { OutlinedTextField(value = text, onValueChange = { text = it }, singleLine = true) },
        confirmButton = {
            TextButton(onClick = { onConfirm(text) }, enabled = text.isNotBlank()) { Text("OK") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

private fun round1(v: Double) = Math.round(v * 10) / 10.0

private fun roundFrequency(hz: Double): Double = when {
    hz < 100 -> Math.round(hz).toDouble()
    hz < 1000 -> Math.round(hz / 5) * 5.0
    else -> Math.round(hz / 10) * 10.0
}

private fun parseFrequency(text: String): Double? {
    val t = text.trim().lowercase().removeSuffix("hz").trim()
    val value = if (t.endsWith("k")) t.dropLast(1).toDoubleOrNull()?.times(1000) else t.toDoubleOrNull()
    return value?.takeIf { it in 20.0..20000.0 }
}
