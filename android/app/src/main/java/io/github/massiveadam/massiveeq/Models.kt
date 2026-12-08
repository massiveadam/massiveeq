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
)

@Serializable
data class ProfileInfo(
    val id: String,
    val name: String,
    val text: String,
    @SerialName("manual_trim_db") val manualTrimDb: Double = 0.0,
    val activatable: Boolean = true,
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
