package io.github.massiveadam.massiveeq

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.media.projection.MediaProjection
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import rikka.shizuku.Shizuku
import java.io.File
import java.util.concurrent.Executors

enum class PlaybackMode { Shizuku, PlaybackCapture }

enum class ShizukuState { NotRunning, NeedsPermission, Ready }

/** Processing choices kept across restarts. */
data class Settings(
    val games: Boolean = true,
    val unlabeled: Boolean = true,
    /** Show the Equalizer APO text editor's button in the editor. */
    val textEditor: Boolean = false,
)

/** One playing stream, as the engine sees it. */
data class Player(val label: String, val packageName: String, val usage: String, val reason: String) {
    val processed get() = reason == "processed"
}

data class EngineInfo(
    val sampleRate: Int = 0,
    val latencyFrames: Int = 0,
    val underruns: Int = 0,
)

data class EngineState(
    /** The user wants systemwide EQ on. */
    val enabled: Boolean = false,
    val mode: PlaybackMode = PlaybackMode.Shizuku,
    val shizuku: ShizukuState = ShizukuState.NotRunning,
    val connected: Boolean = false,
    val running: Boolean = false,
    val output: Output? = null,
    /** What plays on [output]: a profile name, or null when unprocessed. */
    val profileName: String? = null,
    val filtersOff: Boolean = false,
    val globalBypass: Boolean = false,
    val error: String? = null,
    val info: EngineInfo = EngineInfo(),
    val captureStatus: String? = null,
    val captureActive: Boolean = false,
) {
    /** On, but the engine gave up; [error] says why. */
    val stopped get() = enabled && !running && error != null
}

/**
 * Owns the connection to the selected playback engine and decides what it plays: the
 * profile assigned to the current output, a live editor draft, or nothing.
 * One per process ([App.controller]); all library and engine calls run on a
 * single background thread, in order.
 */
class Controller(private val context: Context) {
    val library = Library(context)
    val sync = Sync(context)
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "massiveeq-controller") }
    private val dispatcher = worker.asCoroutineDispatcher()
    val scope = CoroutineScope(SupervisorJob() + dispatcher)
    private val prefs = context.getSharedPreferences("controller", Context.MODE_PRIVATE)

    private val initialMode = if (prefs.getBoolean(PLAYBACK_CAPTURE, false)) PlaybackMode.PlaybackCapture else PlaybackMode.Shizuku
    private val _state = MutableStateFlow(
        EngineState(mode = initialMode, enabled = initialMode == PlaybackMode.Shizuku && prefs.getBoolean(ENABLED, false)),
    )
    val state: StateFlow<EngineState> = _state.asStateFlow()
    private val _settings = MutableStateFlow(
        Settings(
            games = prefs.getBoolean(GAMES, true),
            unlabeled = prefs.getBoolean(UNLABELED, true),
            textEditor = prefs.getBoolean(TEXT_EDITOR, false),
        ),
    )
    val settings: StateFlow<Settings> = _settings.asStateFlow()
    private val _sync = MutableStateFlow(SyncStatus())
    val syncStatus: StateFlow<SyncStatus> = _sync.asStateFlow()
    private val _syncing = MutableStateFlow(false)
    val syncing: StateFlow<Boolean> = _syncing.asStateFlow()
    private val syncLock = Mutex()
    private var pendingSync: kotlinx.coroutines.Job? = null
    private val _library = MutableStateFlow(LibraryState())
    val libraryState: StateFlow<LibraryState> = _library.asStateFlow()

    @Volatile private var engine: IEngine? = null
    private var shizukuConnection: ServiceConnection? = null
    /** An unsaved editor draft for a profile, played instead of its saved text. */
    private var draft: Draft? = null
    /** A profile that couldn't load stopped the engine; the next one that loads starts it again. */
    private var stoppedByLoad = false
    /** When the engine was last brought back by itself, to give up if it keeps stopping. */
    private val restarts = ArrayDeque<Long>()

    private data class Draft(val profileId: String, val text: String, val trimDb: Double)

    private val userServiceArgs = Shizuku.UserServiceArgs(ComponentName(context, EngineService::class.java))
        .daemon(false)
        .processNameSuffix("engine")
        .debuggable(BuildConfig.DEBUG)
        .version(ENGINE_VERSION)

    // Ignore callbacks queued by an engine the user has already stopped or replaced.
    private fun engineListener(owner: IEngine) = object : IEngineListener.Stub() {
        override fun onRoute(type: Int, productName: String, address: String) {
            val output = Outputs.from(type, productName, address)
            scope.launch {
                if (engine !== owner || (output.key == _state.value.output?.key && _state.value.error == null)) return@launch
                Outputs.remember(context, output)
                _state.update { it.copy(output = output) }
                applyNow()
            }
        }

        override fun onStopped(error: String) {
            scope.launch {
                if (engine !== owner) return@launch
                Log.w(TAG, "engine stopped: $error")
                val retry = _state.value.mode == PlaybackMode.Shizuku && mayRestart()
                _state.update { it.copy(running = false, error = if (retry) null else error) }
                if (!retry) return@launch
                kotlinx.coroutines.delay(RESTART_DELAY_MS)
                if (engine === owner && !_state.value.running) startEngine()
            }
        }
    }

    init {
        Shizuku.addBinderReceivedListenerSticky { scope.launch { refreshShizuku() } }
        Shizuku.addBinderDeadListener {
            scope.launch {
                if (_state.value.mode == PlaybackMode.Shizuku) {
                    engine = null
                    shizukuConnection = null
                    _state.update { it.copy(shizuku = ShizukuState.NotRunning, connected = false, running = false) }
                } else {
                    _state.update { it.copy(shizuku = ShizukuState.NotRunning) }
                }
            }
        }
        Shizuku.addRequestPermissionResultListener { _, _ -> scope.launch { refreshShizuku() } }
        scope.launch {
            _state.update { it.copy(output = it.output ?: currentOutputGuess()) }
            reloadLibrary()
            account { _sync.value = runCatching { sync.status() }.getOrDefault(SyncStatus()) }
            // While the app runs (the EQ service keeps it alive), check in now
            // and then; after a failure, back off so an outage isn't hammered.
            var backoff = SYNC_FIRST_BACKOFF_MS
            while (true) {
                val wait = if (syncNow() != null) {
                    backoff.also { backoff = (backoff * 2).coerceAtMost(SYNC_MAX_BACKOFF_MS) }
                } else {
                    backoff = SYNC_FIRST_BACKOFF_MS
                    SYNC_INTERVAL_MS
                }
                // Give or take 20%, so devices don't all check in together.
                kotlinx.coroutines.delay((wait * (0.8 + 0.4 * Math.random())).toLong())
            }
        }
    }

    /** Runs [block] on the controller thread, the library's only writer. */
    suspend fun <T> withLibrary(block: (Library) -> T): T =
        kotlinx.coroutines.withContext(dispatcher) { block(library) }

    // --- user actions -----------------------------------------------------

    fun enable() {
        if (_state.value.mode != PlaybackMode.Shizuku) return
        prefs.edit().putBoolean(ENABLED, true).apply()
        _state.update { it.copy(enabled = true, error = null) }
        context.startForegroundService(Intent(context, ControllerService::class.java))
        scope.launch {
            restarts.clear()
            refreshShizuku()
        }
    }

    fun selectMode(mode: PlaybackMode) = scope.launch {
        if (_state.value.mode == mode) return@launch
        stopEngine()
        prefs.edit().putBoolean(PLAYBACK_CAPTURE, mode == PlaybackMode.PlaybackCapture)
            .putBoolean(ENABLED, false).apply()
        _state.update {
            it.copy(mode = mode, enabled = false, connected = false, running = false, error = null,
                info = EngineInfo(), captureStatus = null, captureActive = false)
        }
        stopController()
    }

    fun disable() = scope.launch {
        stopEngine()
        prefs.edit().putBoolean(ENABLED, false).apply()
        _state.update {
            it.copy(enabled = false, connected = false, running = false, error = null,
                info = EngineInfo(), captureStatus = null, captureActive = false)
        }
        stopController()
    }

    private fun stopController() {
        context.stopService(Intent(context, ControllerService::class.java))
    }

    private fun stopEngine() {
        val active = engine
        engine = null
        activeProjection = null
        val connection = shizukuConnection
        shizukuConnection = null
        runCatching { active?.stop() }
        connection?.let { runCatching { Shizuku.unbindUserService(userServiceArgs, it, true) } }
    }

    fun startPlaybackCapture(consent: Intent) {
        if (_state.value.mode != PlaybackMode.PlaybackCapture || _state.value.enabled) return
        runCatching {
            context.startForegroundService(ControllerService.playbackCaptureIntent(context, consent))
        }.onFailure { _state.update { state -> state.copy(error = it.message) } }
    }

    fun onPlaybackCaptureGranted(projection: MediaProjection) = scope.launch {
        if (_state.value.mode != PlaybackMode.PlaybackCapture || engine != null) {
            projection.stop()
            return@launch
        }
        val backend = runCatching {
            ProjectionEngine(context, projection, { message -> captureEnded(projection, message) }) { status, active ->
                scope.launch {
                    if (activeProjection === projection) {
                        _state.update { it.copy(captureStatus = status, captureActive = active) }
                    }
                }
            }
        }.getOrElse {
            projection.stop()
            _state.update { state -> state.copy(error = it.message ?: "Could not create the DSP engine.") }
            stopController()
            return@launch
        }
        engine = backend
        activeProjection = projection
        _state.update { it.copy(enabled = true, connected = true, error = null) }
        startEngine()
        if (!_state.value.running) {
            val error = _state.value.error
            stopCapture(error)
        }
    }

    private var activeProjection: MediaProjection? = null

    fun captureEnded(projection: MediaProjection, message: String?) = scope.launch {
        if (activeProjection === projection && _state.value.mode == PlaybackMode.PlaybackCapture) {
            stopCapture(message)
        }
    }

    private fun stopCapture(message: String?) {
        activeProjection = null
        stopEngine()
        _state.update {
            it.copy(enabled = false, connected = false, running = false, error = message,
                info = EngineInfo(), captureStatus = null, captureActive = false)
        }
        stopController()
    }

    fun capturePermissionDenied(message: String) {
        _state.update { if (it.mode == PlaybackMode.PlaybackCapture && !it.enabled) it.copy(error = message) else it }
    }

    fun requestShizukuPermission() {
        if (Shizuku.pingBinder() && Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
            Shizuku.requestPermission(PERMISSION_REQUEST)
        }
    }

    /** Library edits: reload and replay what the current output should hear, and sync soon. */
    fun libraryChanged() = scope.launch {
        reloadLibrary()
        applyNow()
        scheduleSync()
    }

    // --- account sync -------------------------------------------------------

    /** Syncs a few seconds after the last edit, so a knob turn is one upload. */
    private fun scheduleSync() {
        if (!_sync.value.signedIn) return
        pendingSync?.cancel()
        pendingSync = scope.launch {
            kotlinx.coroutines.delay(SYNC_DEBOUNCE_MS)
            syncNow()
        }
    }

    /** The app came to the front: catch up if the last sync is a while ago. */
    fun appOpened() {
        val last = _sync.value.lastSync ?: 0L
        if (_sync.value.signedIn && System.currentTimeMillis() - last > SYNC_ON_OPEN_AFTER_MS) {
            scope.launch { syncNow() }
        }
    }

    // Account metadata has one writer. Native storage operations share a
    // separate short lock with the editor; HTTP never owns that lock.
    private suspend fun <T> account(block: suspend () -> T): T = syncLock.withLock {
        withContext(Dispatchers.IO + NonCancellable) { block() }
    }

    suspend fun syncNow(): String? = account {
        if (!_sync.value.signedIn) return@account null
        _syncing.value = true
        try {
            val result = runCatching { sync.sync() }
            _sync.value = runCatching { sync.status() }.getOrDefault(_sync.value)
            if (result.getOrNull()?.changed != false) withContext(dispatcher) {
                reloadLibrary()
                applyNow()
            }
            result.exceptionOrNull()?.message
        } finally {
            _syncing.value = false
        }
    }

    suspend fun startSignIn(email: String): String? = account {
        runCatching { sync.startSignIn(email) }.exceptionOrNull()?.message
    }

    suspend fun finishSignIn(email: String, code: String): String? = account {
        runCatching { _sync.value = sync.finishSignIn(email, code) }.exceptionOrNull()?.message
    } ?: syncNow()

    suspend fun signOut(): String? = account {
        runCatching { _sync.value = sync.signOut() }.exceptionOrNull()?.message
    }

    suspend fun deleteAccount(): String? = account {
        runCatching { _sync.value = sync.deleteAccount() }.exceptionOrNull()?.message
    }

    suspend fun setSyncServer(server: String): String? = account {
        runCatching { _sync.value = sync.setServer(server) }.exceptionOrNull()?.message
    }

    /** Plays an unsaved draft of [profileId] if the current output uses it. */
    fun preview(profileId: String, text: String, trimDb: Double) = scope.launch {
        draft = Draft(profileId, text, trimDb)
        applyNow()
    }

    /**
     * Plays or renews the listening tone (ToneSettings JSON) through the
     * Shizuku engine, or with null fades it out. The engine stops a tone that
     * isn't renewed within five seconds.
     */
    fun tone(settings: String?) = scope.launch {
        runCatching { engine?.tone(settings) }
    }

    fun endPreview() = scope.launch {
        if (draft != null) {
            draft = null
            applyNow()
        }
    }

    fun toggleFiltersOff() = scope.launch {
        val output = _state.value.output ?: return@launch
        val bypassed = output.key in _library.value.bypassedDevices
        _library.value = library.setBypass(output.key, !bypassed)
        applyNow()
    }

    fun setBypass(outputKey: String, bypassed: Boolean) = scope.launch {
        _library.value = library.setBypass(outputKey, bypassed)
        applyNow()
    }

    fun setGlobalBypass(bypassed: Boolean) = scope.launch {
        _library.value = library.setGlobalBypass(bypassed)
        applyNow()
    }

    fun assign(outputKey: String, profileId: String?) = scope.launch {
        _library.value = library.assign(outputKey, profileId)
        applyNow()
    }

    fun refreshStatus() = scope.launch {
        val status = runCatching { engine?.status() }.getOrNull() ?: return@launch
        val json = runCatching { org.json.JSONObject(status) }.getOrNull() ?: return@launch
        _state.update {
            it.copy(
                running = json.optBoolean("running"),
                captureStatus = json.optString("capture_status").ifEmpty { null },
                captureActive = json.optBoolean("capture_active"),
                info = EngineInfo(
                    sampleRate = json.optInt("sample_rate"),
                    latencyFrames = json.optInt("latency_frames"),
                    underruns = json.optInt("underruns"),
                ),
            )
        }
    }

    /** What plays now and whether the engine gets it; empty when the engine is not connected. */
    suspend fun players(): List<Player> = kotlinx.coroutines.withContext(dispatcher) {
        val raw = runCatching { engine?.players() }.getOrNull() ?: return@withContext emptyList()
        runCatching {
            val array = org.json.JSONArray(raw)
            (0 until array.length()).map { i ->
                val o = array.getJSONObject(i)
                Player(o.optString("label"), o.optString("package"), o.optString("usage"), o.optString("reason"))
            }
        }.getOrDefault(emptyList())
    }

    fun updateSettings(transform: (Settings) -> Settings) = scope.launch {
        val next = transform(_settings.value)
        prefs.edit().putBoolean(GAMES, next.games).putBoolean(UNLABELED, next.unlabeled)
            .putBoolean(TEXT_EDITOR, next.textEditor).apply()
        _settings.value = next
        pushSettings()
    }

    private fun pushSettings() {
        val engine = engine ?: return
        val s = _settings.value
        val options = org.json.JSONObject().put("games", s.games).put("unlabeled", s.unlabeled).toString()
        val error = runCatching { engine.configure(options) }.getOrElse { it.message ?: "configure failed" }
        if (error.isNotEmpty()) _state.update { it.copy(error = error) }
    }

    // --- internals ----------------------------------------------------------

    private fun refreshShizuku() {
        val shizuku = when {
            !Shizuku.pingBinder() -> ShizukuState.NotRunning
            Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED -> ShizukuState.NeedsPermission
            else -> ShizukuState.Ready
        }
        _state.update { it.copy(shizuku = shizuku) }
        if (shizuku != ShizukuState.Ready || _state.value.mode != PlaybackMode.Shizuku ||
            !_state.value.enabled || shizukuConnection != null
        ) return

        val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
                val owner = this
                scope.launch {
                    if (shizukuConnection !== owner) return@launch
                    engine = IEngine.Stub.asInterface(binder)
                    _state.update { it.copy(connected = engine != null) }
                    startEngine()
                }
            }

            override fun onServiceDisconnected(name: ComponentName?) {
                val owner = this
                scope.launch {
                    if (shizukuConnection !== owner) return@launch
                    engine = null
                    shizukuConnection = null
                    // The engine's process ended. Bring it back, or the EQ stays
                    // off while its switch says on.
                    val retry = mayRestart()
                    _state.update {
                        it.copy(connected = false, running = false,
                            error = if (retry) null else "The engine keeps stopping. Turn EQ off and on to try again.")
                    }
                    if (!retry) return@launch
                    kotlinx.coroutines.delay(RESTART_DELAY_MS)
                    refreshShizuku()
                }
            }
        }
        shizukuConnection = connection
        runCatching { Shizuku.bindUserService(userServiceArgs, connection) }.onFailure {
            shizukuConnection = null
            _state.update { state -> state.copy(error = "Could not start the engine: ${it.message}") }
        }
    }

    /** Whether the engine may be started again by itself; false once it has stopped too often. */
    private fun mayRestart(): Boolean {
        val now = android.os.SystemClock.elapsedRealtime()
        while (restarts.isNotEmpty() && now - restarts.first() > RESTART_WINDOW_MS) restarts.removeFirst()
        if (restarts.size >= MAX_RESTARTS) return false
        restarts.addLast(now)
        return true
    }

    private fun startEngine() {
        val engine = engine ?: return
        runCatching {
            engine.setListener(engineListener(engine))
            pushSettings()
            if (!applyNow()) return
            val error = engine.start()
            _state.update { it.copy(running = error.isEmpty(), error = error.ifEmpty { null }) }
            refreshStatus()
        }.onFailure { error ->
            Log.e(TAG, "engine start failed", error)
            _state.update { it.copy(running = false, error = error.message) }
        }
    }

    private fun reloadLibrary() {
        _library.value = runCatching { library.state() }
            .onFailure { Log.e(TAG, "library", it) }
            .getOrDefault(_library.value)
        if (_library.value.profiles.isEmpty()) {
            // First run: start with an empty profile, like the desktop.
            // Assigned to the current output so editing it is heard right away.
            runCatching {
                val profile = library.create("My EQ")
                _state.value.output?.let { library.assign(it.key, profile.id) }
            }
            _library.value = runCatching { library.state() }.getOrDefault(_library.value)
        }
    }

    private data class AssetStamp(val path: String, val inode: Long, val size: Long, val modified: Long)
    private var loadedAssets: Pair<IEngine, List<AssetStamp>>? = null

    private fun applyNow(): Boolean {
        val engine = engine
        return runCatching {
            val output = checkNotNull(_state.value.output ?: currentOutputGuess()) { "No audio output selected" }
            if (_state.value.output == null) _state.update { it.copy(output = output) }
            val resolved = library.resolve(output.key)
            val error = if (engine == null) "" else
            if (resolved.engineOff) {
                loadedAssets = null
                engine.loadOff()
            } else {
                val draft = draft?.takeIf { it.profileId == resolved.profileId }
                val text = draft?.text ?: resolved.text.orEmpty()
                val trim = draft?.trimDb ?: resolved.trimDb
                val (names, descriptors) = assets(engine, resolved.profileDir, text)
                try {
                    engine.loadProfile(text, trim, resolved.bypassed, names, descriptors)
                } finally {
                    descriptors.forEach { runCatching { it.close() } }
                }
            }
            check(error.isEmpty()) { error }
            val restart = stoppedByLoad && engine != null
            stoppedByLoad = false
            _state.update {
                it.copy(profileName = resolved.takeUnless { r -> r.engineOff }?.name,
                    filtersOff = resolved.bypassed, globalBypass = _library.value.globalBypass,
                    // Loading a profile doesn't fix an engine that stopped for another reason.
                    error = it.error.takeIf { _ -> it.stopped && !restart })
            }
            if (restart) {
                val failure = engine!!.start()
                _state.update { it.copy(running = failure.isEmpty(), error = failure.ifEmpty { null }) }
            }
            true
        }.getOrElse { failure ->
            loadedAssets = null
            stoppedByLoad = engine != null
            runCatching { engine?.stop() }
            _state.update { it.copy(running = false, profileName = null, error = failure.message ?: "Profile load failed") }
            false
        }
    }

    /** Decodes the impulse responses [text] uses; other files in assets/ stay behind. */
    private fun assets(owner: IEngine, profileDir: String?, text: String): Pair<Array<String>, Array<ParcelFileDescriptor>> {
        val previous = loadedAssets
        loadedAssets = null
        if (profileDir == null) return emptyArray<String>() to emptyArray()
        val used = library.parse("", text).convolutions
            .map { File(profileDir, it.path).normalize() }
            .toSet()
        val files = File(profileDir, "assets").listFiles()
            ?.filter { it.isFile && it.normalize() in used }
            .orEmpty()
        if (files.isEmpty()) return emptyArray<String>() to emptyArray()
        val stamps = files.sortedBy { it.path }.map {
            val stat = android.system.Os.stat(it.path)
            AssetStamp(it.path, stat.st_ino, stat.st_size, it.lastModified())
        }
        loadedAssets = owner to stamps
        // A slash cannot occur in a real asset name. An empty list still clears the directory.
        if (previous?.first === owner && previous.second == stamps) return arrayOf("/reuse") to emptyArray()
        val decodedDir = File(context.cacheDir, "decoded-ir").apply {
            deleteRecursively()
            mkdirs()
        }
        val names = ArrayList<String>(files.size)
        val descriptors = ArrayList<ParcelFileDescriptor>(files.size)
        try {
            for ((index, file) in files.withIndex()) {
                val decoded = File(decodedDir, "ir-$index.meir")
                val error = Native.decodeIr(file.absolutePath, decoded.absolutePath)
                check(error.isEmpty()) { error }
                val descriptor = ParcelFileDescriptor.open(decoded, ParcelFileDescriptor.MODE_READ_ONLY)
                decoded.delete()
                names.add(file.name)
                descriptors.add(descriptor)
            }
            return names.toTypedArray() to descriptors.toTypedArray()
        } catch (t: Throwable) {
            descriptors.forEach { runCatching { it.close() } }
            decodedDir.deleteRecursively()
            throw t
        }
    }

    private fun currentOutputGuess(): Output? {
        val audio = context.getSystemService(AudioManager::class.java)
        val media = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build()
        val device = audio.getAudioDevicesForAttributes(media)
            .firstOrNull { it.type != AudioDeviceInfo.TYPE_REMOTE_SUBMIX }
            ?: return null
        val info = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
            .firstOrNull { it.type == device.type && it.address == device.address }
        return Outputs.from(device.type, info?.productName?.toString().orEmpty(), device.address)
    }

    companion object {
        private const val TAG = "MassiveEQ"
        private const val ENABLED = "enabled"
        private const val PLAYBACK_CAPTURE = "playback_capture"
        private const val SYNC_DEBOUNCE_MS = 5_000L
        private const val SYNC_INTERVAL_MS = 45 * 60_000L
        private const val SYNC_FIRST_BACKOFF_MS = 5 * 60_000L
        private const val SYNC_MAX_BACKOFF_MS = 6 * 60 * 60_000L
        private const val SYNC_ON_OPEN_AFTER_MS = 5 * 60_000L
        private const val GAMES = "capture_games"
        private const val UNLABELED = "capture_unlabeled"
        private const val TEXT_EDITOR = "text_editor"
        private const val PERMISSION_REQUEST = 1
        private const val RESTART_DELAY_MS = 1_000L
        private const val RESTART_WINDOW_MS = 60_000L
        private const val MAX_RESTARTS = 3
        /** Bump when EngineService changes so Shizuku restarts it with the new code. */
        private const val ENGINE_VERSION = 11
    }
}
