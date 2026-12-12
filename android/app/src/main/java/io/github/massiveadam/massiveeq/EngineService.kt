package io.github.massiveadam.massiveeq

import android.annotation.SuppressLint
import android.content.AttributionSource
import android.content.Context
import android.content.ContextWrapper
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioPlaybackConfiguration
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.os.Binder
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.Parcel
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject
import org.lsposed.hiddenapibypass.HiddenApiBypass
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.system.exitProcess

/**
 * Runs inside the Shizuku user-service process as the shell user, which holds
 * MODIFY_AUDIO_ROUTING. It registers a loopback AudioPolicy that diverts other
 * apps' media playback here, runs it through the shared MassiveEQ engine
 * (crates/massiveeq-android), and plays it out with an AudioTrack the policy
 * excludes by uid.
 *
 * If this process dies, AudioService drops the policy and playback returns to
 * the normal output by itself.
 */
class EngineService(baseContext: Context) : IEngine.Stub() {
    constructor() : this(systemContext())

    /**
     * Audio server validates that the attribution package belongs to the calling uid,
     * so audio objects must be created from a com.android.shell context, not the app's.
     */
    private val context: Context = ShellContext(baseContext.createPackageContext(SHELL_PACKAGE, 0))

    /** Reports the shell package and uid as its attribution, whatever the base context inherited. */
    private class ShellContext(base: Context) : ContextWrapper(base) {
        private val attribution = AttributionSource.Builder(Process.myUid())
            .setPackageName(SHELL_PACKAGE)
            .build()

        override fun getOpPackageName(): String = SHELL_PACKAGE
        override fun getAttributionSource(): AttributionSource = attribution
    }

    private val lock = Any()
    private val allowedUid: Int = run {
        val fromBase = baseContext.applicationInfo?.takeIf {
            it.packageName == BuildConfig.APPLICATION_ID && it.uid > 0
        }?.uid
        fromBase ?: context.packageManager.getPackageUid(BuildConfig.APPLICATION_ID, 0)
    }
    private val engine: Long
    private val profileDir = File(context.cacheDir, "massiveeq-profile")
    private var policy: Any? = null
    private var worker: Thread? = null
    @Volatile private var currentRecord: AudioRecord? = null
    @Volatile private var currentTrack: AudioTrack? = null
    @Volatile private var running = false
    @Volatile private var lastError = ""
    @Volatile private var framesProcessed = 0L
    @Volatile private var peak = 0f
    @Volatile private var route = ""
    @Volatile private var underruns = 0
    @Volatile private var listener: IEngineListener? = null
    @Volatile private var capturedUsages = DEFAULT_USAGES
    private val callbacks = HandlerThread("massiveeq-callbacks").apply { start() }
    private val callbackHandler = Handler(callbacks.looper)

    /**
     * Whether any app is playing audio the mix takes. While nothing plays, the pump
     * stops recording and playback so audioserver drops its wake locks and the phone
     * can sleep. The policy stays registered, so a new player is still routed here.
     */
    @Volatile private var playersActive = true
    @Volatile private var idle = false
    private val idleLock = Object()
    private val goIdle = Runnable { setPlayersActive(false) }
    /** Uptime until which a listening tone keeps the engine awake with nothing else playing. */
    @Volatile private var toneUntil = 0L
    private val recheckPlayers = Runnable { if (running) onPlayersChanged(currentPlayers()) }
    private val playbackCallback = object : AudioManager.AudioPlaybackCallback() {
        override fun onPlaybackConfigChanged(configs: MutableList<AudioPlaybackConfiguration>?) {
            onPlayersChanged(configs.orEmpty())
        }
    }

    init {
        check(allowedUid > 0) { "could not resolve app uid" }
        HiddenApiBypass.addHiddenApiExemptions("")
        Native.load(baseContext.applicationInfo.nativeLibraryDir)
        engine = Native.engineCreate(SAMPLE_RATE, QUANTUM)
        check(engine != 0L) { "engine could not be created" }
    }

    override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
        val caller = Binder.getCallingUid()
        if (!isCallerAllowed(caller, code, allowedUid, Process.myUid())) {
            Log.w(TAG, "Rejected binder transaction $code from uid $caller")
            throw SecurityException("Unauthorized caller")
        }
        return super.onTransact(code, data, reply, flags)
    }

    override fun start(): String = synchronized(lock) {
        if (running) return ""
        // Permission checks during setup must see the shell uid, not the binder caller (the app).
        val identity = Binder.clearCallingIdentity()
        try {
            startLocked()
            ""
        } catch (t: Throwable) {
            Log.e(TAG, "start failed", t)
            stopLocked()
            lastError = "${t.javaClass.simpleName}: ${t.message}"
            lastError
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
    }

    override fun stop() = synchronized(lock) {
        val identity = Binder.clearCallingIdentity()
        try {
            stopLocked()
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
    }

    override fun tone(settings: String?): String {
        val error = Native.engineTone(engine, settings)
        if (error.isEmpty()) {
            toneUntil = if (settings != null) SystemClock.uptimeMillis() + TONE_KEEPALIVE_MS else 0L
            callbackHandler.post(recheckPlayers)
        }
        return error
    }

    private fun currentPlayers(): List<AudioPlaybackConfiguration> =
        context.getSystemService(AudioManager::class.java).activePlaybackConfigurations

    override fun loadOff(): String = Native.engineLoad(engine, null, null, 0.0, false)

    override fun loadProfile(
        text: String,
        trimDb: Double,
        bypassed: Boolean,
        assetNames: Array<String>,
        assets: Array<ParcelFileDescriptor>,
    ): String = synchronized(lock) {
        try {
            if (!(assets.isEmpty() && assetNames.singleOrNull() == "/reuse")) {
                check(assetNames.size == assets.size) { "asset list mismatch" }
                check(assetNames.size <= MAX_ASSETS) { "too many impulse response assets" }
                // A fresh directory per load, so assets from a previous profile never linger.
                profileDir.deleteRecursively()
                val assetDir = File(profileDir, "assets").apply { mkdirs() }
                for (i in assetNames.indices) {
                    val name = assetNames[i]
                    check(isSafeAssetName(name)) { "invalid asset name" }
                    val target = File(assetDir, name)
                    ParcelFileDescriptor.AutoCloseInputStream(assets[i]).use { input ->
                        target.outputStream().use { copyBounded(input, it, MAX_DECODED_IR_BYTES) }
                    }
                }
            }
            Native.engineLoad(engine, text, profileDir.absolutePath, trimDb, bypassed)
        } catch (t: Throwable) {
            Log.e(TAG, "load failed", t)
            "${t.javaClass.simpleName}: ${t.message}"
        } finally {
            assets.forEach { runCatching { it.close() } }
        }
    }

    override fun setListener(listener: IEngineListener?) {
        this.listener = listener
        currentTrack?.routedDevice?.let(::reportRoute)
    }

    private fun reportRoute(device: AudioDeviceInfo) {
        route = "${device.productName}/${device.type}"
        runCatching { listener?.onRoute(device.type, device.productName.toString(), device.address) }
            .onFailure { Log.w(TAG, "listener gone", it) }
    }

    override fun status(): String = JSONObject()
        .put("running", running)
        .put("idle", idle)
        .put("uid", Process.myUid())
        .put("frames", framesProcessed)
        .put("peak", peak.toDouble())
        .put("underruns", underruns)
        .put("route", route)
        .put("latency_frames", Native.engineLatency(engine).coerceAtLeast(0))
        .put("sample_rate", SAMPLE_RATE)
        .put("error", lastError)
        .toString()

    /**
     * What plays right now and whether it reaches the engine: JSON array of
     * {package, label, usage, state, reason}. reason is "processed", or why not.
     */
    override fun players(): String {
        val identity = Binder.clearCallingIdentity()
        try {
            val audio = context.getSystemService(AudioManager::class.java)
            val pm = context.packageManager
            val out = org.json.JSONArray()
            val usages = capturedUsages.toSet()
            for (config in audio.activePlaybackConfigurations) {
                val uid = clientUid(config)
                if (uid == Process.myUid()) continue
                if (playerState(config) != PLAYER_STATE_STARTED) continue
                val attributes = config.audioAttributes
                val device = config.audioDeviceInfo
                val pkg = pm.getPackagesForUid(uid)?.firstOrNull() ?: "uid $uid"
                val label = runCatching { pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString() }.getOrDefault(pkg)
                val reason = when {
                    !running -> "engine off"
                    device?.type == AudioDeviceInfo.TYPE_REMOTE_SUBMIX -> "processed"
                    attributes.usage !in CAPTURABLE_USAGES -> "not music: Android never lets it be captured"
                    attributes.usage !in usages -> "audio type turned off in settings"
                    attributes.allowedCapturePolicy == AudioAttributes.ALLOW_CAPTURE_BY_NONE -> "the app blocks capture"
                    attributes.allowedCapturePolicy == AudioAttributes.ALLOW_CAPTURE_BY_SYSTEM ->
                        "the app doesn't allow its audio to be captured"
                    else -> "not routed to the engine"
                }
                out.put(
                    JSONObject()
                        .put("package", pkg)
                        .put("label", label)
                        .put("usage", usageName(attributes.usage))
                        .put("device", device?.productName?.toString().orEmpty())
                        .put("reason", reason),
                )
            }
            return out.toString()
        } catch (t: Throwable) {
            Log.e(TAG, "players failed", t)
            return "[]"
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
    }

    /** JSON {games, unlabeled}: which usages besides media to process. Re-registers when running. */
    override fun configure(json: String): String = synchronized(lock) {
        val options = runCatching { JSONObject(json) }.getOrElse { return "bad options: ${it.message}" }
        val usages = buildList {
            add(AudioAttributes.USAGE_MEDIA)
            if (options.optBoolean("games", true)) add(AudioAttributes.USAGE_GAME)
            if (options.optBoolean("unlabeled", true)) add(AudioAttributes.USAGE_UNKNOWN)
        }.toIntArray()
        if (usages.contentEquals(capturedUsages)) return ""
        capturedUsages = usages
        if (!running) return ""
        val identity = Binder.clearCallingIdentity()
        try {
            stopLocked()
            startLocked()
            ""
        } catch (t: Throwable) {
            Log.e(TAG, "restart failed", t)
            stopLocked()
            lastError = "${t.javaClass.simpleName}: ${t.message}"
            lastError
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
    }

    override fun destroy() {
        stop()
        exitProcess(0)
    }

    @SuppressLint("MissingPermission")
    private fun startLocked() {
        // A pump that failed may have left its policy registered; release it first.
        if (policy != null) stopLocked()
        worker?.let { old ->
            if (old.isAlive) old.join(JOIN_TIMEOUT_MS)
            check(!old.isAlive) { "previous audio thread is still stopping" }
            worker = null
        }
        // The remote submix behind a loopback mix only offers 16-bit PCM.
        val captureFormat = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(SAMPLE_RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .build()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setSampleRate(SAMPLE_RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .build()

        val ruleClass = Class.forName("android.media.audiopolicy.AudioMixingRule")
        val ruleUsage = ruleClass.getField("RULE_MATCH_ATTRIBUTE_USAGE").getInt(null)
        val ruleUid = ruleClass.getField("RULE_MATCH_UID").getInt(null)
        val ruleBuilder = Class.forName("android.media.audiopolicy.AudioMixingRule\$Builder")
            .getConstructor().newInstance()
        val addMixRule = ruleBuilder.javaClass.getMethod("addMixRule", Int::class.java, Any::class.java)
        for (usage in capturedUsages) {
            addMixRule.invoke(ruleBuilder, ruleUsage, AudioAttributes.Builder().setUsage(usage).build())
        }
        ruleBuilder.javaClass.getMethod("excludeMixRule", Int::class.java, Any::class.java)
            .invoke(ruleBuilder, ruleUid, Process.myUid())
        // Players that allow capture by the system only stay out: the
        // privileged-capture flag that would include them limits the mix to
        // 16 kHz (it exists for assistants), which is useless for music.
        val rule = ruleBuilder.javaClass.getMethod("build").invoke(ruleBuilder)

        val mixClass = Class.forName("android.media.audiopolicy.AudioMix")
        val loopBack = mixClass.getField("ROUTE_FLAG_LOOP_BACK").getInt(null)
        val mixBuilder = Class.forName("android.media.audiopolicy.AudioMix\$Builder")
            .getConstructor(ruleClass).newInstance(rule)
        mixBuilder.javaClass.getMethod("setFormat", AudioFormat::class.java).invoke(mixBuilder, captureFormat)
        mixBuilder.javaClass.getMethod("setRouteFlags", Int::class.java).invoke(mixBuilder, loopBack)
        val mix = mixBuilder.javaClass.getMethod("build").invoke(mixBuilder)

        val policyBuilder = Class.forName("android.media.audiopolicy.AudioPolicy\$Builder")
            .getConstructor(Context::class.java).newInstance(context)
        policyBuilder.javaClass.getMethod("addMix", mixClass).invoke(policyBuilder, mix)
        val newPolicy = policyBuilder.javaClass.getMethod("build").invoke(policyBuilder)!!

        val audioManager = context.getSystemService(AudioManager::class.java)
        val result = AudioManager::class.java
            .getMethod("registerAudioPolicy", newPolicy.javaClass)
            .invoke(audioManager, newPolicy) as Int
        check(result == 0) { "registerAudioPolicy returned $result" }
        policy = newPolicy

        val record = createLoopbackRecord(newPolicy, mix!!, captureFormat)
        currentRecord = record
        check(record.state == AudioRecord.STATE_INITIALIZED) { "loopback AudioRecord not initialized" }

        val minTrack = AudioTrack.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT)
        val track = AudioTrack.Builder()
            .setContext(context)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setAudioFormat(format)
            .setBufferSizeInBytes(minTrack * 2)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()

        val captureBufferFrames = record.bufferSizeInFrames
        var limitedA2dpBuffer = false
        currentTrack = track
        track.addOnRoutingChangedListener(routeChanged@ { routed: AudioTrack ->
            if (routed !== currentTrack) return@routeChanged
            val device = routed.routedDevice ?: return@routeChanged
            val a2dp = device.type == AudioDeviceInfo.TYPE_BLUETOOTH_A2DP
            if (a2dp || limitedA2dpBuffer) {
                // Keep enough room for the loopback recorder's bursts. Leaving the
                // entire output queue writable adds delay on top of the Bluetooth sink.
                runCatching {
                    val currentFrames = routed.bufferSizeInFrames
                    val targetFrames = if (a2dp) {
                        minOf(currentFrames, captureBufferFrames)
                    } else {
                        routed.bufferCapacityInFrames
                    }
                    val actualFrames = if (targetFrames > 0 && targetFrames != currentFrames) {
                        routed.setBufferSizeInFrames(targetFrames)
                    } else {
                        currentFrames
                    }
                    if (actualFrames > 0) {
                        limitedA2dpBuffer = a2dp
                        if (actualFrames != currentFrames) {
                            Log.d(TAG, "Playback buffer: $currentFrames -> $actualFrames frames, route type ${device.type}")
                        }
                    }
                }.onFailure {
                    Log.w(TAG, "Could not adjust playback buffer", it)
                }
            }
            reportRoute(device)
        }, callbackHandler)

        running = true
        lastError = ""
        framesProcessed = 0
        playersActive = true
        audioManager.registerAudioPlaybackCallback(playbackCallback, callbackHandler)
        // Check on the callback thread, after any callbacks still queued from before,
        // so a stale snapshot cannot idle the engine while something plays.
        callbackHandler.post { if (running) onPlayersChanged(audioManager.activePlaybackConfigurations) }
        worker = Thread({ pump(record, track) }, "massiveeq-pump").also { it.start() }
    }

    /** Runs on callbackHandler. Wakes at once; goes idle only after a quiet spell. */
    private fun onPlayersChanged(configs: List<AudioPlaybackConfiguration>) {
        val usages = capturedUsages
        val toneLeft = toneUntil - SystemClock.uptimeMillis()
        val active = toneLeft > 0 || configs.any {
            clientUid(it) != Process.myUid() &&
                playerState(it) == PLAYER_STATE_STARTED &&
                it.audioAttributes.usage in usages
        }
        callbackHandler.removeCallbacks(goIdle)
        callbackHandler.removeCallbacks(recheckPlayers)
        // A tone that isn't renewed lets the engine idle once it has faded.
        if (toneLeft > 0) callbackHandler.postDelayed(recheckPlayers, toneLeft + 100)
        if (active) setPlayersActive(true) else callbackHandler.postDelayed(goIdle, IDLE_DELAY_MS)
    }

    private fun setPlayersActive(active: Boolean) {
        synchronized(idleLock) {
            playersActive = active
            idleLock.notifyAll()
        }
    }

    /** Called on the pump thread while nothing plays. Returns false if the engine stopped. */
    private fun waitForPlayers(record: AudioRecord, track: AudioTrack): Boolean {
        record.stop()
        track.pause()
        track.flush()
        idle = true
        peak = 0f
        Log.i(TAG, "No players; engine idle")
        try {
            synchronized(idleLock) {
                while (running && !playersActive) idleLock.wait()
            }
        } finally {
            idle = false
        }
        if (!running) return false
        Log.i(TAG, "Player started; engine resumed")
        record.startRecording()
        track.play()
        return true
    }

    /**
     * Same as AudioPolicy.createAudioRecordSink, except the recorder is attributed to the
     * shell package. The framework helper uses the process default (our app package),
     * which audioserver rejects for uid 2000.
     */
    @SuppressLint("MissingPermission")
    private fun createLoopbackRecord(policy: Any, mix: Any, captureFormat: AudioFormat): AudioRecord {
        val addressForTag = policy.javaClass.getDeclaredMethod("addressForTag", mix.javaClass)
            .apply { isAccessible = true }
        val attributes = AudioAttributes.Builder()
        AudioAttributes.Builder::class.java.getMethod("setInternalCapturePreset", Int::class.java)
            .invoke(attributes, MediaRecorder.AudioSource.REMOTE_SUBMIX)
        val addTag = AudioAttributes.Builder::class.java.getMethod("addTag", String::class.java)
        addTag.invoke(attributes, addressForTag.invoke(null, mix) as String)
        addTag.invoke(attributes, AudioRecord::class.java.getField("SUBMIX_FIXED_VOLUME").get(null) as String)
        val format = AudioFormat.Builder(captureFormat)
            .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
            .build()
        val builder = AudioRecord.Builder().setContext(context).setAudioFormat(format)
        AudioRecord.Builder::class.java.getMethod("setAudioAttributes", AudioAttributes::class.java)
            .invoke(builder, attributes.build())
        return builder.build()
    }

    private fun pump(record: AudioRecord, track: AudioTrack) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val samples = QUANTUM * CHANNELS
        val input = ByteBuffer.allocateDirect(samples * 2).order(ByteOrder.nativeOrder())
        val output = ByteBuffer.allocateDirect(samples * 4).order(ByteOrder.nativeOrder())
        var total = framesProcessed
        try {
            check(Native.engineBind(input, output))
            record.startRecording()
            track.play()
            var blockPeak = 0f
            var blocks = 0
            while (running) {
                if (!playersActive && !waitForPlayers(record, track)) break
                input.clear()
                val bytes = record.read(input, samples * 2, AudioRecord.READ_BLOCKING)
                if (!running) break
                if (bytes <= 0) {
                    if (bytes < 0) error("AudioRecord.read returned $bytes")
                    continue
                }
                val stats = Native.engineProcess(engine, bytes / 2)
                val written = stats.toInt() and 0x3fffffff
                check(stats >= 0 && written == bytes / 2) { "engine rejected the audio buffers" }
                if (!running) break
                blockPeak = maxOf(blockPeak, Float.fromBits((stats ushr 32).toInt()))
                output.position(0).limit(written * 4)
                while (output.hasRemaining() && running) {
                    val result = track.write(output, output.remaining(), AudioTrack.WRITE_BLOCKING)
                    check(result >= 0) { "AudioTrack.write returned $result" }
                }
                output.clear()
                total += written / CHANNELS
                if (++blocks % 200 == 0) {
                    framesProcessed = total
                    peak = blockPeak
                    blockPeak = 0f
                    underruns = track.underrunCount
                }
            }
        } catch (t: Throwable) {
            if (running) {
                Log.e(TAG, "pump failed", t)
                lastError = "${t.javaClass.simpleName}: ${t.message}"
                running = false
                runCatching { listener?.onStopped(lastError) }
                // Unregister the policy now: left in place, it keeps sending other
                // apps' media to a mix nobody reads, which silences them.
                callbackHandler.post { synchronized(lock) { if (!running) stopLocked() } }
            }
        } finally {
            framesProcessed = total
            Native.engineUnbind()
            if (currentRecord === record) currentRecord = null
            if (currentTrack === track) currentTrack = null
            runCatching { record.stop() }
            runCatching { record.release() }
            runCatching { track.stop() }
            runCatching { track.release() }
        }
    }

    private fun stopLocked() {
        running = false
        callbackHandler.removeCallbacks(goIdle)
        runCatching {
            context.getSystemService(AudioManager::class.java).unregisterAudioPlaybackCallback(playbackCallback)
        }
        synchronized(idleLock) { idleLock.notifyAll() }
        runCatching { currentRecord?.stop() }
        runCatching { currentTrack?.pause() }
        runCatching { currentTrack?.flush() }
        runCatching { currentTrack?.stop() }
        policy?.let { p ->
            runCatching {
                val audioManager = context.getSystemService(AudioManager::class.java)
                AudioManager::class.java.getMethod("unregisterAudioPolicy", p.javaClass).invoke(audioManager, p)
            }.onFailure { Log.e(TAG, "unregister failed", it) }
        }
        policy = null
        val existing = worker
        if (existing != null) {
            existing.interrupt()
            existing.join(JOIN_TIMEOUT_MS)
            if (!existing.isAlive) {
                worker = null
            } else {
                Log.w(TAG, "pump thread still alive after stop")
            }
        }
        if (worker == null) {
            currentRecord?.let {
                currentRecord = null
                runCatching { it.release() }
            }
            currentTrack?.let {
                currentTrack = null
                runCatching { it.release() }
            }
        }
    }

    companion object {
        private const val TAG = "MassiveEQEngine"
        private const val SHELL_PACKAGE = "com.android.shell"
        private const val SAMPLE_RATE = 48000
        private const val CHANNELS = 2
        /** Most frames per engine call; the loopback read is sized to it. */
        private const val QUANTUM = 256
        private const val JOIN_TIMEOUT_MS = 2_000L
        /** Matches AIDL `void destroy() = 16777114` (`FIRST_CALL_TRANSACTION + 16777114`). */
        internal const val DESTROY_TRANSACTION = IBinder.FIRST_CALL_TRANSACTION + 16777114
        internal const val MAX_ASSETS = 16
        internal const val MAX_DECODED_IR_BYTES = 64L * 1024 * 1024 + 20L

        internal fun isCallerAllowed(callerUid: Int, code: Int, appUid: Int, serviceUid: Int): Boolean {
            if (appUid > 0 && callerUid == appUid) return true
            val isShizukuServer =
                callerUid == serviceUid || callerUid == Process.ROOT_UID || callerUid == Process.SHELL_UID
            if (isShizukuServer &&
                (code == DESTROY_TRANSACTION || code == IBinder.PING_TRANSACTION || code == IBinder.INTERFACE_TRANSACTION)
            ) {
                return true
            }
            return false
        }

        internal fun isSafeAssetName(name: String): Boolean =
            name.isNotEmpty() &&
                name != "." &&
                name != ".." &&
                '/' !in name &&
                '\\' !in name &&
                '\u0000' !in name

        internal fun copyBounded(input: InputStream, output: OutputStream, maxBytes: Long): Long {
            val buffer = ByteArray(16 * 1024)
            var total = 0L
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                total += read
                check(total <= maxBytes) { "decoded impulse response exceeds size limit" }
                output.write(buffer, 0, read)
            }
            return total
        }
        private val DEFAULT_USAGES = intArrayOf(
            AudioAttributes.USAGE_MEDIA,
            AudioAttributes.USAGE_GAME,
            AudioAttributes.USAGE_UNKNOWN,
        )
        /** Usages a loopback mix may take at all (AudioPolicyMix::mixMatch). */
        private val CAPTURABLE_USAGES = setOf(
            AudioAttributes.USAGE_MEDIA,
            AudioAttributes.USAGE_GAME,
            AudioAttributes.USAGE_UNKNOWN,
        )
        private const val PLAYER_STATE_STARTED = 2
        /** How long nothing must play before the engine idles. Short pauses and track changes stay seamless. */
        private const val IDLE_DELAY_MS = 10_000L
        /** As TONE_KEEPALIVE in crates/massiveeq-android/src/engine.rs. */
        private const val TONE_KEEPALIVE_MS = 5_000L

        private fun clientUid(config: AudioPlaybackConfiguration): Int =
            runCatching { config.javaClass.getMethod("getClientUid").invoke(config) as Int }.getOrDefault(-1)

        /** Assumes started if the state can't be read, so the engine stays awake rather than idling. */
        private fun playerState(config: AudioPlaybackConfiguration): Int =
            runCatching { config.javaClass.getMethod("getPlayerState").invoke(config) as Int }
                .getOrDefault(PLAYER_STATE_STARTED)

        private fun usageName(usage: Int): String = when (usage) {
            AudioAttributes.USAGE_MEDIA -> "media"
            AudioAttributes.USAGE_GAME -> "game"
            AudioAttributes.USAGE_UNKNOWN -> "unlabeled"
            AudioAttributes.USAGE_VOICE_COMMUNICATION -> "call"
            AudioAttributes.USAGE_NOTIFICATION, AudioAttributes.USAGE_NOTIFICATION_EVENT -> "notification"
            AudioAttributes.USAGE_NOTIFICATION_RINGTONE -> "ringtone"
            AudioAttributes.USAGE_ALARM -> "alarm"
            AudioAttributes.USAGE_ASSISTANCE_NAVIGATION_GUIDANCE -> "navigation"
            AudioAttributes.USAGE_ASSISTANCE_SONIFICATION -> "system sound"
            AudioAttributes.USAGE_ASSISTANT -> "assistant"
            AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY -> "accessibility"
            else -> "usage $usage"
        }

        @SuppressLint("PrivateApi")
        private fun systemContext(): Context {
            val activityThread = Class.forName("android.app.ActivityThread")
            val thread = activityThread.getMethod("systemMain").invoke(null)
            return activityThread.getMethod("getSystemContext").invoke(thread) as Context
        }
    }
}
