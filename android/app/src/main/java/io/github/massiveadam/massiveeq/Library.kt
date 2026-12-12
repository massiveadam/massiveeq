package io.github.massiveadam.massiveeq

import android.content.Context
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.io.File

class LibraryException(message: String) : Exception(message)

/**
 * The profile library, in the desktop storage layout under the app's files
 * directory. All calls are synchronous file and DSP work: call them off the
 * main thread.
 */
class Library(context: Context) {
    private val dataDir = File(context.filesDir, "data").absolutePath
    private val configDir = File(context.filesDir, "config").absolutePath

    init {
        Native.load()
    }

    fun state(): LibraryState = call(op("list"))

    fun create(name: String): ProfileInfo = call(op("create") { put("name", name) })

    fun put(id: String, name: String, text: String, trimDb: Double, syncBase: String? = null): ProfileInfo =
        call(op("put") {
            put("id", id)
            put("name", name)
            put("text", text)
            syncBase?.let { put("sync_base", it) }
            put("trim_db", trimDb)
        })

    fun importText(name: String, text: String): ProfileInfo =
        call(op("import_text") {
            put("name", name)
            put("text", text)
        })

    /**
     * Copies the impulse response at [path] into the profile's assets and
     * makes it the profile's only convolution; null removes it. The EQ stays.
     */
    fun setConvolution(id: String, path: String?, channels: ChannelSelection, syncBase: String? = null): ProfileInfo =
        call(op("set_stereo_convolution") {
            put("id", id)
            syncBase?.let { put("sync_base", it) }
            put("path", path?.let { kotlinx.serialization.json.JsonPrimitive(it) } ?: JsonNull)
            put("channels", channels.name)
        })

    fun curves(id: String): CurveOverview = call(op("curves") { put("id", id) })

    /** Reads a `frequency, dB` text file into the profile's measurement or target; null removes it. */
    fun setCurve(id: String, kind: CurveKind, path: String?): CurveOverview =
        call(op("set_curve") {
            put("id", id)
            put("kind", if (kind == CurveKind.Measurement) "measurement" else "target")
            put("path", path?.let { kotlinx.serialization.json.JsonPrimitive(it) } ?: JsonNull)
        })

    /** The response of edited [text] plus the profile's curves aligned to it, for the graph. */
    fun listeningPreview(id: String, text: String, trimDb: Double, sampleRate: Double = 48000.0): ListeningPreview =
        call(op("listening_preview") {
            put("id", id)
            put("text", text)
            put("sample_rate", sampleRate)
            put("trim_db", trimDb)
        })

    fun delete(id: String): LibraryState = call(op("delete") { put("id", id) })

    fun assign(device: String, profileId: String?): LibraryState =
        call(op("assign") {
            put("device", device)
            put("profile", profileId?.let { kotlinx.serialization.json.JsonPrimitive(it) } ?: JsonNull)
        })

    fun setBypass(device: String, bypassed: Boolean): LibraryState =
        call(op("set_bypass") {
            put("device", device)
            put("bypassed", bypassed)
        })

    fun setGlobalBypass(bypassed: Boolean): LibraryState =
        call(op("set_global_bypass") { put("bypassed", bypassed) })

    fun resolve(device: String): Resolved = call(op("resolve") { put("device", device) })

    fun parse(name: String, text: String): ProfileDocument =
        call(op("parse") {
            put("name", name)
            put("text", text)
        })

    fun serialize(document: ProfileDocument): String =
        callRaw(op("serialize") { put("document", json.encodeToJsonElement(document)) })
            .jsonPrimitive.content

    fun analyze(text: String, trimDb: Double, sampleRate: Double = 48000.0, preview: Boolean = false): ProfileAnalysis =
        call(op("analyze") {
            put("text", text)
            put("trim_db", trimDb)
            put("sample_rate", sampleRate)
            put("preview", preview)
        })

    fun analyze(document: ProfileDocument, trimDb: Double, id: String?, sampleRate: Double = 48000.0, preview: Boolean = true): ProfileAnalysis =
        call(op("analyze_document") {
            id?.let { put("id", it) }
            put("document", json.encodeToJsonElement(document))
            put("trim_db", trimDb)
            put("sample_rate", sampleRate)
            put("preview", preview)
        })

    fun tone(document: ProfileDocument): Tone =
        call(op("tone") { put("document", json.encodeToJsonElement(document)) })

    fun setBass(document: ProfileDocument, value: Double): ProfileDocument =
        call(op("set_bass") {
            put("document", json.encodeToJsonElement(document))
            put("value", value)
        })

    fun setTilt(document: ProfileDocument, value: Double): ProfileDocument =
        call(op("set_tilt") {
            put("document", json.encodeToJsonElement(document))
            put("value", value)
        })

    /** A by-ear correction at [frequency]; [q] sets a new band's width, or null for the default; boosts stop at [boostCapDb]. */
    fun toneCorrection(
        document: ProfileDocument,
        frequency: Double,
        channels: ChannelSelection,
        deltaDb: Double,
        q: Double?,
        boostCapDb: Double,
    ): ToneCorrection = call(op("tone_correction") {
        put("document", json.encodeToJsonElement(document))
        put("frequency", frequency)
        put("channels", channels.name)
        put("octave", false)
        put("delta_db", deltaDb)
        q?.let { put("q", it) }
        put("boost_cap_db", boostCapDb)
    })

    private inline fun <reified T> call(request: JsonObject): T =
        json.decodeFromJsonElement(callRaw(request))

    private fun callRaw(request: JsonObject): JsonElement {
        val response = json.parseToJsonElement(Native.library(dataDir, configDir, request.toString())).jsonObject
        response["error"]?.let { throw LibraryException(it.jsonPrimitive.content) }
        return response["ok"] ?: throw LibraryException("empty response")
    }

    private fun op(name: String, body: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {}) =
        buildJsonObject {
            put("op", name)
            body()
        }

    companion object {
        val json = Json {
            ignoreUnknownKeys = true
            encodeDefaults = true
            explicitNulls = false
        }
    }
}
