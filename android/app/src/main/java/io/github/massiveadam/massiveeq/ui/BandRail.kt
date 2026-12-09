package io.github.massiveadam.massiveeq.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.massiveadam.massiveeq.Filter

private val BandTouchSize = 48.dp

@Composable
internal fun BandRail(
    filters: List<Filter>,
    selected: Int?,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (filters.isEmpty()) return
    BoxWithConstraints(modifier.fillMaxWidth().height(BandTouchSize)) {
        // Give each log-frequency slot a full touch target even when many bands share it.
        val slotCount = (maxWidth.value / BandTouchSize.value).toInt().coerceAtLeast(1)
        val bandSlots = remember(filters, slotCount) {
            filters.withIndex().sortedBy { it.value.frequency }.groupBy { (_, filter) ->
                freqToX(filter.frequency, slotCount.toFloat()).toInt().coerceIn(0, slotCount - 1)
            }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
        Row(Modifier.fillMaxSize()) {
            repeat(slotCount) { slot ->
                val bands = bandSlots[slot].orEmpty()
                if (bands.isEmpty()) {
                    Box(Modifier.weight(1f))
                } else {
                    BandRailSlot(bands, selected, onSelect, Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun BandRailSlot(
    bands: List<IndexedValue<Filter>>,
    selectedBand: Int?,
    onSelect: (Int) -> Unit,
    modifier: Modifier,
) {
    val single = bands.singleOrNull()
    val active = bands.any { it.index == selectedBand }
    val description = single?.let { "Band ${it.index + 1}, ${formatFrequency(it.value.frequency)} Hz" }
        ?: "${bands.size} nearby bands, ${formatFrequency(bands.first().value.frequency)} to ${formatFrequency(bands.last().value.frequency)} Hz"
    var expanded by remember(bands) { mutableStateOf(false) }
    Box(modifier.height(BandTouchSize)) {
        Box(
            Modifier.fillMaxSize()
                .clickable(role = Role.Button) {
                    if (single != null) onSelect(single.index) else expanded = true
                }
                .semantics {
                    contentDescription = description
                    selected = active
                },
            contentAlignment = Alignment.Center,
        ) {
            val dotCount = bands.size.coerceAtMost(3)
            val ink = when {
                active -> Palette.text
                bands.any { it.value.enabled } -> Palette.muted
                else -> Palette.faint
            }
            Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                repeat(dotCount) {
                    Canvas(Modifier.size(if (dotCount == 1) 7.dp else 4.dp)) {
                        val radius = size.minDimension / 2 - 0.5.dp.toPx()
                        if (active || dotCount > 1) {
                            drawCircle(ink, radius)
                        } else {
                            drawCircle(ink, radius, style = Stroke(1.dp.toPx()))
                        }
                    }
                }
            }
        }
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
            shape = RectangleShape,
            containerColor = Palette.surface,
        ) {
            bands.forEach { (index, filter) ->
                val gain = if (filter.kind.hasGain) " · ${formatDb(filter.gainDb)} dB" else ""
                val bypass = if (filter.enabled) "" else " · OFF"
                DropdownMenuItem(
                    text = {
                        Text(
                            "${index + 1} · ${filter.kind.apo} · ${formatFrequency(filter.frequency)} Hz$gain$bypass",
                            style = Type.interfaceLabel.copy(color = if (index == selectedBand) Palette.text else Palette.muted),
                        )
                    },
                    onClick = {
                        expanded = false
                        onSelect(index)
                    },
                )
            }
        }
    }
}
