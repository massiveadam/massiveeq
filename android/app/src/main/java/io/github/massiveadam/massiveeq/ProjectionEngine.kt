package io.github.massiveadam.massiveeq

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.audiofx.AudioEffect
import android.media.audiofx.DynamicsProcessing
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import org.lsposed.hiddenapibypass.HiddenApiBypass
import rikka.shizuku.SystemServiceHelper
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicLong

/** In-app capture and playback. Only the original stream's mute uses an Android effect. */
internal class ProjectionEngine(
    private val context: Context,
    private val projection: MediaProjection,
    private val ended: (String) -> Unit,
    private val captureChanged: (String, Boolean) -> Unit,
) : IEngine.Stub() {
    private val nativeHandle: Long
    private val callbacks = HandlerThread("massiveeq-capture-control").apply { start() }
    private val handler = Handler(callbacks.looper)
    private val assetsDir = File(context.cacheDir, "playback-capture-profile")
    private val nativeLock = Any()
    private val mutingLock = Any()
    private data class MutedEffect(val effect: DynamicsProcessing, val wasEnabled: Boolean, val gains: List<Float>)
    private val muted = mutableMapOf<Int, MutedEffect>()
    private var refusedSessions = emptySet<Int>()
    private val lastSignal = AtomicLong()
    private var record: AudioRecord? = null
    private var track: AudioTrack? = null
    private var pump: Thread? = null
    @Volatile private var closed = false
    @Volatile private var usages = captureUsages(true, true)
    @Volatile private var routed: AudioDeviceInfo? = null
    @Volatile private var running = false
    @Volatile private var listener: IEngineListener? = null
    @Volatile private var sessions = emptyList<PlaybackCaptureRoutes.PlayerSession>()
    @Volatile private var mutedIds = emptySet<Int>()
    @Volatile private var frames = 0L
    @Volatile private var underruns = 0
    @Volatile private var peak = 0f
    @Volatile private var captureStatus = "Start music or a video to check capture."

    /**
     * True while nothing plays. The pump then stops capture and playback so
     * audioserver releases its wake locks; route polling stops too. A started
     * player wakes it through playbackCallback. Only the handler thread enters
     * idle; the callback (also on the handler thread) or stop() leave it.
     */
    @Volatile private var idle = false
    private val idleLock = Object()
    private var quietSince = 0L

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            synchronized(mutingLock) {
                running = false
                restoreOriginal(track)
            }
            ended("Android ended playback capture. Turn EQ on to start again.")
        }
    }

    private val playbackCallback = object : AudioManager.AudioPlaybackCallback() {
        override fun onPlaybackConfigChanged(configs: MutableList<android.media.AudioPlaybackConfiguration>?) {
            if (idle) {
                if (configs.orEmpty().none(::isCapturablePlayer)) return
                wake()
            }
            // Also after a wake: the pump may never have reached its idle wait,
            // and route checks (which mute the original) only restart here.
            nextDump = 0L
            handler.removeCallbacks(checkRoutes)
            handler.post(checkRoutes)
        }
    }

    private val audio = context.getSystemService(AudioManager::class.java)
    // Keep the fast signal-loss watchdog even when the expensive route dump backs off.
    private var nextDump = 0L
    private val checkRoutes = object : Runnable {
        override fun run() {
            if (!running || idle) return
            val currentRecord = record ?: return
            val currentTrack = track ?: return
            val checkedAt = SystemClock.elapsedRealtime()
            if (checkedAt < nextDump && checkedAt - lastSignal.get() < SIGNAL_TIMEOUT_MS) {
                handler.postDelayed(this, POLL_MS)
                return
            }
            val routes = runCatching {
                val binder = checkNotNull(SystemServiceHelper.getSystemService("media.audio_policy"))
                val (reader, writer) = ParcelFileDescriptor.createPipe()
                val dump = ParcelFileDescriptor.AutoCloseInputStream(reader).bufferedReader().use { input ->
                    writer.use { binder.dumpAsync(it.fileDescriptor, emptyArray()) }
                    input.readText()
                }
                PlaybackCaptureRoutes.read(dump, currentRecord.audioSessionId, Process.myUid())
            }.onFailure { Log.w(TAG, "Cannot read playback routes", it) }.getOrNull()
            synchronized(mutingLock) {
                if (!running) return
                val oldStatus = captureStatus
                val previous = mutedIds
                val wasActive = previous.isNotEmpty()
                reconcile(routes, currentTrack)
                if (captureStatus != oldStatus || wasActive != mutedIds.isNotEmpty()) announceCapture()
                // Nothing playing on any output (not only nothing captured).
                val now = SystemClock.elapsedRealtime()
                if (routes == null || sessions.isNotEmpty()) {
                    quietSince = 0L
                } else if (quietSince == 0L) {
                    quietSince = now
                } else if (now - quietSince >= IDLE_DELAY_MS && mutedIds.isEmpty()) {
                    quietSince = 0L
                    idle = true
                    Log.i(TAG, "No players; capture idle")
                    return
                }
                val stable = routes != null && wasActive && previous == mutedIds
                nextDump = if (stable) now + 2_000L else 0L
                handler.postDelayed(this, POLL_MS)
            }
        }
    }

    init {
        try {
            Native.load()
            nativeHandle = Native.engineCreate(RATE, QUANTUM)
            check(nativeHandle != 0L) { "DSP engine could not be created." }
        } catch (error: Throwable) {
            callbacks.quitSafely()
            throw error
        }
    }

    @SuppressLint("MissingPermission")
    override fun start(): String {
        if (running) return ""
        return runCatching {
            check(!closed)
            check(canReadRoutes(context)) { "ADB setup is required for Playback capture." }
            HiddenApiBypass.addHiddenApiExemptions("Landroid/os/ServiceManager;", "Landroid/media/AudioPlaybackConfiguration;")
            projection.registerCallback(projectionCallback, Handler(context.mainLooper))
            val capture = AudioPlaybackCaptureConfiguration.Builder(projection).apply {
                usages.forEach { addMatchingUsage(it) }
                excludeUid(Process.myUid())
            }.build()
            val inputFormat = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(RATE)
                .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                .build()
            val minInput = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_STEREO, AudioFormat.ENCODING_PCM_16BIT)
            check(minInput > 0) { "This device cannot record 48 kHz stereo playback." }
            val input = AudioRecord.Builder()
                .setAudioFormat(inputFormat)
                .setAudioPlaybackCaptureConfig(capture)
                .setBufferSizeInBytes(maxOf(minInput, QUANTUM * 4) * 2)
                .build()
            record = input
            check(input.state == AudioRecord.STATE_INITIALIZED) { "Playback capture could not start." }

            val outputFormat = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                .setSampleRate(RATE)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                .build()
            val minOutput = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT)
            check(minOutput > 0) { "This device cannot play 48 kHz stereo audio." }
            val output = AudioTrack.Builder()
                .setAudioFormat(outputFormat)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE)
                        .build(),
                )
                .setBufferSizeInBytes(maxOf(minOutput, QUANTUM * 8) * 2)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .build()
            track = output
            check(output.state == AudioTrack.STATE_INITIALIZED) { "Playback output could not start." }
            output.setVolume(0f)
            output.addOnRoutingChangedListener({ routing ->
                nextDump = 0L
                handler.removeCallbacks(checkRoutes)
                handler.post(checkRoutes)
                routing.routedDevice?.let { device ->
                    routed = device
                    listener?.onRoute(device.type, device.productName.toString(), device.address)
                }
            }, handler)

            input.startRecording()
            check(input.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "Android denied playback capture." }
            output.play()
            synchronized(nativeLock) {
                check(!closed) { "Playback capture engine is closed." }
                running = true
                audio.registerAudioPlaybackCallback(playbackCallback, handler)
                handler.post(checkRoutes)
                pump = Thread({ process(input, output) }, "massiveeq-capture-audio").also { it.start() }
            }
            ""
        }.getOrElse { error ->
            Log.w(TAG, "Could not start", error)
            stop()
            error.message ?: "Playback capture could not start."
        }
    }

    private fun reconcile(routes: List<PlaybackCaptureRoutes.PlayerSession>?, output: AudioTrack) {
        sessions = routes.orEmpty()
        val captured = sessions.filter { it.captured }.map { it.id }.toSet()
        // One Android effect attaches to one output thread. A shared session
        // must be completely captured and have a single original output.
        val unsafeSession = sessions.filter { it.id in captured }.groupBy { it.id }.values.any { clients ->
            clients.any { !it.captured || it.outputHandle == null } ||
                clients.map { it.outputHandle }.distinct().size != 1 ||
                clients.map { it.uid }.distinct().size != 1
        }
        val hasSignal = SystemClock.elapsedRealtime() - lastSignal.get() < SIGNAL_TIMEOUT_MS
        if (captured != refusedSessions) refusedSessions = emptySet()
        if (routes == null || captured.isEmpty() || unsafeSession || !hasSignal) {
            restoreOriginal(output)
            captureStatus = when {
                routes == null -> "Waiting for Android to report the playback route."
                unsafeSession -> "A shared audio session cannot be muted safely."
                captured.isEmpty() -> "Waiting for playback from a compatible app."
                else -> "Waiting for audio from the capture stream."
            }
            return
        }
        if (captured == refusedSessions) {
            captureStatus = REFUSED_STATUS
            return
        }
        if (mutedIds == captured && muted.values.all { it.effect.hasControl() && it.effect.enabled }) return

        // Verify every claimed session before making the processed copy audible.
        restoreOriginal(output)
        try {
            for (session in captured) {
                // Let any other equalizer retain control of its effect.
                val effect = DynamicsProcessing(Int.MIN_VALUE, session, null)
                try {
                    check(effect.hasControl()) { "Another equalizer controls this session." }
                    val gains = List(effect.channelCount) { effect.getInputGainByChannelIndex(it) }
                    muted[session] = MutedEffect(effect, effect.enabled, gains)
                } catch (error: RuntimeException) {
                    effect.release()
                    throw error
                }
                effect.setInputGainAllChannelsTo(-200f)
                check(effect.setEnabled(true) == AudioEffect.SUCCESS && effect.enabled) {
                    "Android could not mute the original stream."
                }
                effect.setControlStatusListener { current, control ->
                    if (!control) lostMute(current, output)
                }
                effect.setEnableStatusListener { current, enabled ->
                    if (!enabled) lostMute(current, output)
                }
            }
            check(output.setVolume(1f) == AudioTrack.SUCCESS) { "Could not enable processed playback." }
            mutedIds = captured
            captureStatus = "Processing captured playback."
        } catch (error: RuntimeException) {
            restoreOriginal(output)
            refusedSessions = captured
            captureStatus = REFUSED_STATUS
            Log.w(TAG, "Playing original audio", error)
        }
    }

    private fun lostMute(effect: AudioEffect, output: AudioTrack) = synchronized(mutingLock) {
        if (muted.values.any { it.effect === effect }) {
            refusedSessions = mutedIds
            restoreOriginal(output)
            captureStatus = "Lost control of the original audio session."
            announceCapture()
        }
    }

    private fun announceCapture() = captureChanged(captureStatus, mutedIds.isNotEmpty())

    private fun isCapturablePlayer(config: android.media.AudioPlaybackConfiguration): Boolean {
        val state = runCatching {
            config.javaClass.getMethod("getPlayerState").invoke(config) as Int
        }.getOrDefault(PLAYER_STATE_STARTED)
        val attributes = config.audioAttributes
        return state == PLAYER_STATE_STARTED &&
            attributes.usage in usages &&
            attributes.allowedCapturePolicy != AudioAttributes.ALLOW_CAPTURE_BY_NONE
    }

    private fun wake() {
        synchronized(idleLock) {
            if (!idle) return
            idle = false
            idleLock.notifyAll()
        }
    }

    /** Pump thread. Returns false if the engine stopped while idle. */
    private fun waitWhileIdle(input: AudioRecord, output: AudioTrack): Boolean {
        input.stop()
        output.pause()
        output.flush()
        peak = 0f
        synchronized(idleLock) {
            while (idle && running && !closed) idleLock.wait()
        }
        if (!running || closed) return false
        Log.i(TAG, "Player started; capture resumed")
        input.startRecording()
        check(input.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "Android denied playback capture." }
        output.play()
        return true
    }

    /** Caller holds mutingLock. Silence our copy before returning the original. */
    private fun restoreOriginal(output: AudioTrack?) {
        runCatching { output?.setVolume(0f) }
        mutedIds = emptySet()
        val old = muted.values.toList()
        muted.clear()
        old.forEach { (effect, wasEnabled, gains) ->
            runCatching { effect.setControlStatusListener(null) }
            runCatching { effect.setEnableStatusListener(null) }
            runCatching {
                if (effect.hasControl()) {
                    gains.forEachIndexed { channel, gain -> effect.setInputGainbyChannel(channel, gain) }
                    effect.setEnabled(wasEnabled)
                }
            }
            runCatching { effect.release() }
        }
    }

    private fun process(input: AudioRecord, output: AudioTrack) {
        val samples = QUANTUM * 2
        val source = ByteBuffer.allocateDirect(samples * 2).order(ByteOrder.nativeOrder())
        val target = ByteBuffer.allocateDirect(samples * 4).order(ByteOrder.nativeOrder())
        var total = frames
        try {
            check(Native.engineBind(source, target))
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            var blockPeak = 0f
            var blocks = 0
            var lastPublished = -16
            while (running && !closed) {
                if (idle && !waitWhileIdle(input, output)) break
                val bytes = input.read(source, source.capacity(), AudioRecord.READ_BLOCKING)
                if (!running || closed) break
                check(bytes >= 0) { "AudioRecord.read returned $bytes." }
                if (bytes == 0) continue
                val count = bytes / 2
                val stats = Native.engineProcess(nativeHandle, count)
                val written = stats.toInt() and 0x3fffffff
                check(stats >= 0 && written == count) { "DSP rejected playback data." }
                if ((stats and (1L shl 30)) != 0L && blocks - lastPublished >= 16) {
                    lastSignal.set(SystemClock.elapsedRealtime())
                    lastPublished = blocks
                }
                blockPeak = maxOf(blockPeak, Float.fromBits((stats ushr 32).toInt()))
                target.position(0).limit(written * 4)
                while (target.hasRemaining() && running) {
                    val result = output.write(target, target.remaining(), AudioTrack.WRITE_BLOCKING)
                    check(result >= 0) { "AudioTrack.write returned $result." }
                }
                total += written / 2
                if (++blocks % 200 == 0) {
                    frames = total
                    peak = blockPeak
                    underruns = output.underrunCount
                    blockPeak = 0f
                }
            }
        } catch (error: Throwable) {
            if (running) {
                synchronized(mutingLock) {
                    running = false
                    restoreOriginal(output)
                }
                ended(error.message ?: "Playback capture stopped.")
            }
        } finally {
            frames = total
            Native.engineUnbind()
        }
    }

    override fun stop() {
        val worker: Thread?
        synchronized(nativeLock) {
            if (closed) return
            closed = true
            synchronized(mutingLock) {
                running = false
                restoreOriginal(track)
            }
            handler.removeCallbacksAndMessages(null)
            runCatching { audio.unregisterAudioPlaybackCallback(playbackCallback) }
            synchronized(idleLock) { idleLock.notifyAll() }
            runCatching { projection.unregisterCallback(projectionCallback) }
            runCatching { record?.stop() }
            runCatching { track?.pause() }
            runCatching { projection.stop() }
            worker = pump
            pump = null
        }
        val input = record
        val output = track
        val release = {
            runCatching { input?.release() }
            runCatching { output?.release() }
            Native.engineDestroy(nativeHandle)
        }
        worker?.join(1000)
        if (worker?.isAlive != true) {
            release()
        } else {
            // A blocked platform read or write must not leave the original muted
            // or see its recorder, track or engine handle freed. Reclaim them
            // after the thread exits.
            Thread({
                worker.join()
                release()
            }, "massiveeq-capture-cleanup").start()
        }
        callbacks.quitSafely()
    }

    override fun destroy() = stop()

    /** The capture pump idles when nothing plays, so a tone alone would never sound. */
    override fun tone(settings: String?): String = "The tone needs the Shizuku engine."

    override fun loadOff(): String = synchronized(nativeLock) {
        check(!closed) { "Playback capture engine is closed." }
        Native.engineLoad(nativeHandle, null, null, 0.0, false)
    }

    override fun loadProfile(
        text: String,
        trimDb: Double,
        bypassed: Boolean,
        assetNames: Array<String>,
        assets: Array<ParcelFileDescriptor>,
    ): String = synchronized(nativeLock) {
        check(!closed) { "Playback capture engine is closed." }
        runCatching {
            if (!(assets.isEmpty() && assetNames.singleOrNull() == "/reuse")) {
                check(assetNames.size == assets.size) { "asset list mismatch" }
                check(assetNames.size <= EngineService.MAX_ASSETS) { "too many impulse response assets" }
                assetsDir.deleteRecursively()
                val files = File(assetsDir, "assets").apply { mkdirs() }
                for (i in assetNames.indices) {
                    val name = assetNames[i]
                    check(EngineService.isSafeAssetName(name)) { "invalid asset name" }
                    // The local call and the controller share descriptors. Duplicate
                    // before handing ownership to the input stream.
                    ParcelFileDescriptor.AutoCloseInputStream(
                        ParcelFileDescriptor.dup(assets[i].fileDescriptor),
                    ).use { input ->
                        File(files, name).outputStream().use {
                            EngineService.copyBounded(input, it, EngineService.MAX_DECODED_IR_BYTES)
                        }
                    }
                }
            }
            Native.engineLoad(nativeHandle, text, assetsDir.absolutePath, trimDb, bypassed)
        }.getOrElse { it.message ?: "Could not load the profile." }
    }

    override fun setListener(listener: IEngineListener?) {
        this.listener = listener
        routed?.let { listener?.onRoute(it.type, it.productName.toString(), it.address) }
    }

    override fun status(): String {
        val latency = synchronized(nativeLock) {
            check(!closed) { "Playback capture engine is closed." }
            Native.engineLatency(nativeHandle).coerceAtLeast(0)
        }
        return JSONObject()
            .put("running", running)
            .put("idle", idle)
            .put("sample_rate", if (running) RATE else 0)
            .put("latency_frames", latency)
            .put("underruns", underruns)
            .put("frames", frames)
            .put("peak", peak.toDouble())
            .put("capture_status", captureStatus)
            .put("capture_active", mutedIds.isNotEmpty())
            .toString()
    }

    override fun players(): String = JSONArray().apply {
        for (session in sessions.distinctBy { it.uid to it.id }) {
            val pkg = context.packageManager.getPackagesForUid(session.uid)?.firstOrNull() ?: "UID ${session.uid}"
            val label = runCatching {
                val pm = context.packageManager
                pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
            }.getOrDefault(pkg)
            put(JSONObject().put("package", pkg).put("label", label).put("usage", session.usage.lowercase())
                .put("reason", when {
                    session.id in mutedIds -> "processed"
                    session.captured -> "playing original audio until the capture is ready"
                    else -> "Android didn't route this session to playback capture"
                }))
        }
    }.toString()

    override fun configure(json: String): String {
        val options = JSONObject(json)
        val next = captureUsages(options.optBoolean("games", true), options.optBoolean("unlabeled", true))
        if (running && next != usages) {
            ended("Audio types changed. Turn EQ on to start playback capture again.")
        }
        usages = next
        return ""
    }

    companion object {
        private const val TAG = "MassiveEQCapture"
        private const val RATE = 48_000
        private const val QUANTUM = 256
        private const val POLL_MS = 350L
        private const val SIGNAL_TIMEOUT_MS = 1_500L
        /** The usual cause is an app running its own effect on the session. The log has the exact error. */
        private const val REFUSED_STATUS = "Can't EQ this app. It may be using its own audio effect."

        /** Nothing must play this long before capture idles. */
        private const val IDLE_DELAY_MS = 10_000L
        private const val PLAYER_STATE_STARTED = 2
        const val DUMP_PERMISSION = "android.permission.DUMP"

        fun canReadRoutes(context: Context): Boolean =
            context.checkSelfPermission(DUMP_PERMISSION) == android.content.pm.PackageManager.PERMISSION_GRANTED

        private fun captureUsages(games: Boolean, unlabeled: Boolean): List<Int> = buildList {
            add(AudioAttributes.USAGE_MEDIA)
            if (games) add(AudioAttributes.USAGE_GAME)
            if (unlabeled) add(AudioAttributes.USAGE_UNKNOWN)
        }
    }
}
