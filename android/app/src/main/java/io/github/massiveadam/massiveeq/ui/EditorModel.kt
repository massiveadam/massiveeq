package io.github.massiveadam.massiveeq.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import io.github.massiveadam.massiveeq.ChannelSelection
import io.github.massiveadam.massiveeq.Controller
import io.github.massiveadam.massiveeq.CurveKind
import io.github.massiveadam.massiveeq.CurveOverlay
import io.github.massiveadam.massiveeq.CurveOverview
import io.github.massiveadam.massiveeq.Filter
import io.github.massiveadam.massiveeq.FilterKind
import io.github.massiveadam.massiveeq.Library
import io.github.massiveadam.massiveeq.ProfileAnalysis
import io.github.massiveadam.massiveeq.ProfileDocument
import io.github.massiveadam.massiveeq.ProfileInfo
import io.github.massiveadam.massiveeq.Tone
import io.github.massiveadam.massiveeq.ToneCorrection
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.sample
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** One restorable editor state, as the desktop's `editing::Snapshot`. */
data class Snapshot(val document: ProfileDocument, val trimDb: Double)

data class EditorState(
    val profileId: String? = null,
    val name: String = "",
    val document: ProfileDocument = ProfileDocument(),
    val trimDb: Double = 0.0,
    val analysis: ProfileAnalysis? = null,
    /** The profile's measurement and target, if any, and their traces for the graph. */
    val curves: CurveOverview = CurveOverview(),
    val overlay: CurveOverlay? = null,
    val tone: Tone = Tone(),
    val selected: Int? = null,
    val canUndo: Boolean = false,
    val canRedo: Boolean = false,
    val error: String? = null,
    val saved: Boolean = true,
)

/**
 * The profile editor. Every edit plays at once on the output that uses the
 * profile, and saves after a short pause, like the desktop's live editing.
 */
@OptIn(FlowPreview::class)
class EditorModel(private val controller: Controller) : ViewModel() {
    private val library: Library = controller.library
    private val _state = MutableStateFlow(EditorState())
    val state: StateFlow<EditorState> = _state.asStateFlow()

    // Undo history with bursts: a drag or knob turn is one step.
    private val past = ArrayDeque<Snapshot>()
    private val future = ArrayDeque<Snapshot>()
    private var burstOpen = false

    private val edits = MutableStateFlow<Snapshot?>(null)
    /** The saved profile the editor last loaded or wrote, to notice outside changes (sync). */
    private var baseline: ProfileInfo? = null
    private val saves = Mutex()
    private var loadJob: Job? = null

    init {
        // Response curve for the graph, always for the newest edit.
        viewModelScope.launch(Dispatchers.Default) {
            edits.sample(16).collectLatest { snapshot ->
                snapshot ?: return@collectLatest
                val (analysis, overlay) = analyze(snapshot.document, snapshot.trimDb)
                val tone = runCatching { library.tone(snapshot.document) }.getOrDefault(Tone())
                if (edits.value === snapshot) _state.update { it.copy(analysis = analysis, overlay = overlay, tone = tone) }
            }
        }
        // Live preview on the engine.
        viewModelScope.launch(Dispatchers.Default) {
            edits.debounce(30).collectLatest { snapshot ->
                val id = _state.value.profileId ?: return@collectLatest
                snapshot ?: return@collectLatest
                val text = runCatching { library.serialize(snapshot.document) }.getOrNull() ?: return@collectLatest
                controller.preview(id, text, snapshot.trimDb)
            }
        }
        // Autosave after a pause.
        viewModelScope.launch {
            edits.debounce(600).collectLatest { snapshot ->
                snapshot ?: return@collectLatest
                save(snapshot)
            }
        }
    }

    /** The library changed: reload the open profile if it changed elsewhere and has no unsaved edits. */
    fun libraryUpdated(profile: ProfileInfo) {
        val base = baseline ?: return
        if (profile.id != base.id || !_state.value.saved) return
        if (profile.syncBase == base.syncBase && profile.text == base.text && profile.name == base.name && profile.manualTrimDb == base.manualTrimDb) return
        _state.update { it.copy(profileId = null) }
        open(profile)
    }

    fun open(profile: ProfileInfo) {
        if (profile.id == _state.value.profileId) return
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            if (!flushPending()) return@launch
            val document = withContext(Dispatchers.Default) {
                runCatching { library.parse(profile.name, profile.text) }.getOrNull()
            } ?: return@launch
            val curves = withContext(Dispatchers.Default) {
                runCatching { library.curves(profile.id) }.getOrDefault(CurveOverview())
            }
            if (!_state.value.saved) return@launch
            past.clear()
            future.clear()
            burstOpen = false
            controller.endPreview()
            baseline = profile
            _state.value = EditorState(
                profileId = profile.id,
                name = profile.name,
                document = document,
                trimDb = profile.manualTrimDb,
                curves = curves,
            )
            edits.value = null
            refreshAnalysis()
        }
    }

    private fun refreshAnalysis() {
        val s = _state.value
        viewModelScope.launch(Dispatchers.Default) {
            val (analysis, overlay) = analyze(s.document, s.trimDb)
            val tone = runCatching { library.tone(s.document) }.getOrDefault(Tone())
            if (_state.value.profileId == s.profileId && _state.value.document == s.document && _state.value.trimDb == s.trimDb) {
                _state.update { it.copy(analysis = analysis, overlay = overlay, tone = tone) }
            }
        }
    }

    /**
     * The response for the graph, and when the profile has curves, the
     * measurement, target and predicted result aligned to it. Call off the main thread.
     */
    private fun analyze(document: ProfileDocument, trimDb: Double): Pair<ProfileAnalysis?, CurveOverlay?> {
        val s = _state.value
        val id = s.profileId
        if (id != null && s.curves.any) {
            val preview = runCatching {
                library.listeningPreview(id, library.serialize(document), trimDb)
            }.getOrNull()
            if (preview != null) return preview.analysis to preview.overlay
        }
        return runCatching { library.analyze(document, trimDb, id) }.getOrNull() to null
    }

    /**
     * Loads a `frequency, dB` text file as the measurement or target, or
     * removes it when [path] is null. Returns the problem, or null when it worked.
     */
    suspend fun setCurve(kind: CurveKind, path: String?): String? {
        val id = _state.value.profileId ?: return "No profile is open"
        val result = runCatching { controller.withLibrary { it.setCurve(id, kind, path) } }
        val curves = result.getOrElse { return it.message ?: "Could not read the curve" }
        _state.update { if (it.profileId == id) it.copy(curves = curves, overlay = null) else it }
        controller.libraryChanged()
        refreshAnalysis()
        return null
    }

    // --- editing ------------------------------------------------------------

    /** Ends the current burst: the next edit starts a new undo step. */
    fun checkpoint() {
        burstOpen = false
    }

    private fun edit(document: ProfileDocument = _state.value.document, trimDb: Double = _state.value.trimDb) {
        val current = Snapshot(_state.value.document, _state.value.trimDb)
        val next = Snapshot(document, trimDb)
        if (next == current) return
        if (!burstOpen) {
            past.addLast(current)
            if (past.size > HISTORY_LIMIT) past.removeFirst()
            burstOpen = true
        }
        future.clear()
        _state.update {
            it.copy(
                document = document,
                trimDb = trimDb,
                canUndo = past.isNotEmpty(),
                canRedo = false,
                saved = false,
                error = null,
            )
        }
        edits.value = next
    }

    fun undo() {
        val previous = past.removeLastOrNull() ?: return
        burstOpen = false
        future.addLast(Snapshot(_state.value.document, _state.value.trimDb))
        restore(previous)
    }

    fun redo() {
        val next = future.removeLastOrNull() ?: return
        burstOpen = false
        past.addLast(Snapshot(_state.value.document, _state.value.trimDb))
        restore(next)
    }

    private fun restore(snapshot: Snapshot) {
        _state.update {
            it.copy(
                document = snapshot.document,
                trimDb = snapshot.trimDb,
                canUndo = past.isNotEmpty(),
                canRedo = future.isNotEmpty(),
                selected = it.selected?.takeIf { index -> index < snapshot.document.filters.size },
                saved = false,
            )
        }
        edits.value = snapshot
    }

    fun select(index: Int?) = _state.update { it.copy(selected = index) }

    fun updateBand(index: Int, transform: (Filter) -> Filter) {
        val filters = _state.value.document.filters
        if (index !in filters.indices) return
        val updated = sanitize(transform(filters[index]))
        edit(document = _state.value.document.copy(filters = filters.toMutableList().also { it[index] = updated }))
    }

    fun addBand(frequency: Double, gainDb: Double) {
        val document = _state.value.document
        if (document.filters.size >= MAX_FILTERS) {
            _state.update { it.copy(error = "A profile holds at most $MAX_FILTERS bands per ear") }
            return
        }
        checkpoint()
        val filter = sanitize(Filter(kind = FilterKind.Peaking, frequency = frequency, gainDb = gainDb, q = 1.41))
        edit(document = document.copy(filters = document.filters + filter))
        checkpoint()
        _state.update { it.copy(selected = document.filters.size) }
    }

    fun deleteBand(index: Int) {
        val filters = _state.value.document.filters
        if (index !in filters.indices) return
        checkpoint()
        edit(document = _state.value.document.copy(filters = filters.filterIndexed { i, _ -> i != index }))
        checkpoint()
        _state.update { it.copy(selected = null) }
    }


    fun setTilt(value: Double) = toneEdit { library.setTilt(it, value) }

    /** Plays, renews or (null) stops the listening tone; see [Controller.tone]. */
    fun tone(settings: String?) = controller.tone(settings)

    /**
     * A tone-panel press: [deltaDb] at [frequency] for [channels], adjusting the
     * nearest band within a twelfth of an octave or adding one [q] wide. Each
     * press is its own undo step; the band it touched becomes selected.
     */
    fun toneCorrection(
        frequency: Double,
        channels: ChannelSelection,
        deltaDb: Double,
        q: Double?,
        boostCapDb: Double,
    ): ToneCorrection? {
        val result = runCatching { library.toneCorrection(_state.value.document, frequency, channels, deltaDb, q, boostCapDb) }
            .onFailure { e -> _state.update { it.copy(error = e.message) } }
            .getOrNull() ?: return null
        result.document?.let {
            checkpoint()
            edit(document = it)
            checkpoint()
        }
        result.index?.let { index -> _state.update { it.copy(selected = index) } }
        return result
    }

    private fun toneEdit(apply: (ProfileDocument) -> ProfileDocument) {
        val document = runCatching { apply(_state.value.document) }
            .onFailure { e -> _state.update { it.copy(error = e.message) } }
            .getOrNull() ?: return
        edit(document = document)
    }

    fun setTrim(value: Double) = edit(trimDb = value.coerceIn(-24.0, 24.0))

    /**
     * Switches between automatic gain and the profile's own preamp. As on the
     * desktop, manual starts at the level now playing, so nothing jumps;
     * automatic starts from its own match again.
     */
    fun setManualPreamp(manual: Boolean) {
        val s = _state.value
        if (s.document.manualPreamp == manual) return
        val level = if (manual) s.analysis?.effectiveGainDb ?: 0.0 else 0.0
        checkpoint()
        edit(
            document = s.document.copy(manualPreamp = manual),
            trimDb = (Math.floor(level * 10) / 10).coerceIn(-24.0, 24.0),
        )
        checkpoint()
    }

    fun setPreamp(value: Double) {
        val document = _state.value.document
        val others = document.preamps.filter { it.channels != ChannelSelection.All }
        val preamps = if (value == 0.0) others else listOf(io.github.massiveadam.massiveeq.ChannelGain(ChannelSelection.All, value)) + others
        edit(document = document.copy(preamps = preamps))
    }

    /** Replaces the document with edited APO text; returns the problems, or null when applied. */
    suspend fun applyText(text: String): String? {
        val name = _state.value.name
        val document = withContext(Dispatchers.Default) { runCatching { library.parse(name, text) }.getOrNull() }
            ?: return "Could not read the text"
        val errors = document.diagnostics.filter { it.level == io.github.massiveadam.massiveeq.DiagnosticLevel.Error }
        if (errors.isNotEmpty()) return errors.joinToString("\n") { "Line ${it.line}: ${it.message}" }
        checkpoint()
        edit(document = document.copy(name = name))
        checkpoint()
        _state.update { it.copy(selected = null) }
        return null
    }

    suspend fun text(): String = withContext(Dispatchers.Default) {
        runCatching { library.serialize(_state.value.document) }.getOrDefault("")
    }

    // --- saving ---------------------------------------------------------------

    private suspend fun save(snapshot: Snapshot): Boolean = saves.withLock {
        val s = _state.value
        val id = s.profileId ?: return@withLock false
        val base = baseline?.takeIf { it.id == id } ?: return@withLock false
        if (s.document != snapshot.document || s.trimDb != snapshot.trimDb) return@withLock false
        if (s.saved) return@withLock true
        // Cancellation after the disk commit must not skip updating the baseline.
        withContext(NonCancellable) {
            val result = runCatching {
                val text = withContext(Dispatchers.Default) { library.serialize(snapshot.document) }
                controller.withLibrary { it.put(id, s.name, text, snapshot.trimDb, base.syncBase) }
            }
            if (_state.value.profileId != id) return@withContext false
            result.onSuccess { baseline = it }
            _state.update {
                val same = it.document == snapshot.document && it.trimDb == snapshot.trimDb && it.name == s.name
                it.copy(saved = same && result.isSuccess, error = result.exceptionOrNull()?.message)
            }
            if (result.isSuccess) controller.libraryChanged()
            if (_state.value.saved) controller.endPreview()
            _state.value.saved
        }
    }

    /**
     * Makes the impulse response at [path] the profile's convolution, or
     * removes it when null. Returns the problem, or null when it worked.
     * Reloads the profile afterwards; undo history starts again, because
     * undoing past the change would drop the IR without removing its file.
     */
    suspend fun setImpulse(path: String?, channels: ChannelSelection): String? {
        val id = _state.value.profileId ?: return "No profile is open"
        if (!flushPending() || _state.value.profileId != id) return _state.value.error ?: "Save the current edits first"
        val base = baseline ?: return "No profile is open"
        val result = runCatching { controller.withLibrary { it.setConvolution(id, path, channels, base.syncBase) } }
        if (!_state.value.saved || _state.value.profileId != id) return "The editor changed while updating the impulse response"
        val profile = result.getOrElse { return it.message ?: "Could not change the impulse response" }
        controller.libraryChanged()
        _state.update { it.copy(profileId = null) }
        open(profile)
        return null
    }

    /** Saves an edit still waiting for its debounce, e.g. before switching profiles. */
    suspend fun flushPending(): Boolean {
        val s = _state.value
        return s.saved || save(Snapshot(s.document, s.trimDb))
    }

    fun rename(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) return
        _state.update { it.copy(saved = false, name = trimmed, document = it.document.copy(name = trimmed)) }
        viewModelScope.launch { save(Snapshot(_state.value.document, _state.value.trimDb)) }
    }

    override fun onCleared() {
        controller.endPreview()
        super.onCleared()
    }

    private fun sanitize(filter: Filter): Filter = filter.copy(
        frequency = filter.frequency.coerceIn(MIN_FREQUENCY, MAX_FREQUENCY),
        gainDb = filter.gainDb.coerceIn(-MAX_GAIN, MAX_GAIN),
        q = filter.q.coerceIn(MIN_Q, MAX_Q),
    )

    companion object {
        const val MIN_FREQUENCY = 20.0
        const val MAX_FREQUENCY = 20000.0
        const val MAX_GAIN = 30.0
        const val MIN_Q = 0.1
        const val MAX_Q = 20.0
        const val MAX_FILTERS = 64
        private const val HISTORY_LIMIT = 100
    }
}
