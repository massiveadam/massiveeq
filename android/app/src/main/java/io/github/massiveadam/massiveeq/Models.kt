package io.github.massiveadam.massiveeq

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

// Mirrors of massiveeq-core's serde types (crates/massiveeq-core/src/model.rs).

@Serializable
enum class ChannelSelection { All, Left, Right }

@Serializable
enum class FilterKind(val apo: String, val label: String) {
    Peaking("PK", "Peak"),
    LowShelf("LSC", "Low shelf"),
    HighShelf("HSC", "High shelf"),
    LowPass("LPQ", "Low pass"),
    HighPass("HPQ", "High pass"),
    BandPass("BP", "Band pass"),
    Notch("NO", "Notch"),
    AllPass("AP", "All pass"),
    ;

    val hasGain: Boolean get() = this == Peaking || this == LowShelf || this == HighShelf
}

@Serializable
data class Filter(
    val enabled: Boolean = true,
    val kind: FilterKind = FilterKind.Peaking,
    val frequency: Double = 1000.0,
    @SerialName("gain_db") val gainDb: Double = 0.0,
    val q: Double = 0.707,
    /** Octaves, when the profile gave a bandwidth instead of a Q. */
    val bandwidth: Double? = null,
    val channels: ChannelSelection = ChannelSelection.All,
)

@Serializable
data class ChannelGain(val channels: ChannelSelection, @SerialName("gain_db") val gainDb: Double)

@Serializable
data class GraphicPoint(val frequency: Double, @SerialName("gain_db") val gainDb: Double)

@Serializable
data class GraphicEq(val channels: ChannelSelection, val points: List<GraphicPoint>)

@Serializable
data class Convolution(val channels: ChannelSelection, val path: String)

@Serializable
enum class DiagnosticLevel { Warning, Error }

@Serializable
data class Diagnostic(
    val level: DiagnosticLevel,
    val line: Int,
    val source: String,
    val message: String,
)

@Serializable
data class ProfileDocument(
    val name: String = "",
    val preamps: List<ChannelGain> = emptyList(),
    val filters: List<Filter> = emptyList(),
    @SerialName("graphic_eqs") val graphicEqs: List<GraphicEq> = emptyList(),
    val convolutions: List<Convolution> = emptyList(),
    val diagnostics: List<Diagnostic> = emptyList(),
    @SerialName("tilt_db_per_octave") val tiltDbPerOctave: Double = 0.0,
    @SerialName("manual_preamp") val manualPreamp: Boolean = false,
)

@Serializable
data class ProfileInfo(
    val id: String,
    val name: String,
    val text: String,
    @SerialName("manual_trim_db") val manualTrimDb: Double = 0.0,
    val activatable: Boolean = true,
    @SerialName("sync_base") val syncBase: String = "",
    val diagnostics: List<Diagnostic> = emptyList(),
)

@Serializable
data class LibraryState(
    val profiles: List<ProfileInfo> = emptyList(),
    val assignments: Map<String, String> = emptyMap(),
    @SerialName("bypassed_devices") val bypassedDevices: List<String> = emptyList(),
    @SerialName("global_bypass") val globalBypass: Boolean = false,
)

@Serializable
data class ResponsePoint(val frequency: Double, @SerialName("gain_db") val gainDb: Double)

@Serializable
data class ChannelAnalysis(
    @SerialName("preamp_db") val preampDb: Double,
    @SerialName("peak_db") val peakDb: Double,
    val response: List<ResponsePoint>,
)

@Serializable
data class ProfileAnalysis(
    val left: ChannelAnalysis,
    val right: ChannelAnalysis,
    @SerialName("match_gain_db") val matchGainDb: Double,
    @SerialName("manual_trim_db") val manualTrimDb: Double,
    @SerialName("safety_attenuation_db") val safetyAttenuationDb: Double,
    @SerialName("effective_gain_db") val effectiveGainDb: Double,
    @SerialName("headroom_limited") val headroomLimited: Boolean,
)

/** What the engine should play on an output. */
@Serializable
data class Resolved(
    @SerialName("engine_off") val engineOff: Boolean,
    @SerialName("profile_id") val profileId: String? = null,
    val name: String? = null,
    val text: String? = null,
    @SerialName("profile_dir") val profileDir: String? = null,
    @SerialName("trim_db") val trimDb: Double = 0.0,
    val bypassed: Boolean = false,
)

/** An Android output, keyed so assignments survive reconnects. */
@Serializable
data class Output(val key: String, val label: String, val type: Int)

@Serializable
data class Tone(
    @SerialName("bass_db") val bassDb: Double = 0.0,
    @SerialName("tilt_db_per_octave") val tiltDbPerOctave: Double = 0.0,
)

@Serializable
enum class CurveKind {
    @SerialName("measurement") Measurement,
    @SerialName("target") Target,
}

/** One curve point; a target range has `low` below `high`, other curves have them equal. */
@Serializable
data class CurvePoint(val frequency: Double, val low: Double, val high: Double)

/** Which curves a profile carries, as `massiveeq-core`'s `CurveOverview`. */
@Serializable
data class CurveOverview(
    val measurement: Boolean = false,
    val target: Boolean = false,
    @SerialName("target_range") val targetRange: Boolean = false,
    @SerialName("per_ear") val perEar: Boolean = false,
    @SerialName("measurement_name") val measurementName: String? = null,
    @SerialName("target_name") val targetName: String? = null,
) {
    val any get() = measurement || target
}

/** The curves as the graph draws them, already aligned to the EQ's level. */
@Serializable
data class CurveOverlay(
    val target: List<CurvePoint> = emptyList(),
    @SerialName("measurement_left") val measurementLeft: List<CurvePoint> = emptyList(),
    @SerialName("measurement_right") val measurementRight: List<CurvePoint> = emptyList(),
    @SerialName("corrected_left") val correctedLeft: List<CurvePoint> = emptyList(),
    @SerialName("corrected_right") val correctedRight: List<CurvePoint> = emptyList(),
)

@Serializable
data class ListeningPreview(val analysis: ProfileAnalysis, val overlay: CurveOverlay)

/** What a tone-panel press did; see `tone_correction` in the core. */
@Serializable
data class ToneCorrection(
    /** The edited profile, or null when nothing changed. */
    val document: ProfileDocument? = null,
    /** A boost was held back at the +3 dB limit. */
    val capped: Boolean = false,
    /** The band added or adjusted. */
    val index: Int? = null,
)
