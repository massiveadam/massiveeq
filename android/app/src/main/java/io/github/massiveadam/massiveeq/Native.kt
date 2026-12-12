package io.github.massiveadam.massiveeq

import java.nio.ByteBuffer

/** JNI bridge to crates/massiveeq-android. */
object Native {
    private var loaded = false

    /** Loads the library normally, or by path in the Shizuku process. */
    @Synchronized
    fun load(nativeLibraryDir: String? = null) {
        if (loaded) return
        try {
            System.loadLibrary("massiveeq_android")
        } catch (error: UnsatisfiedLinkError) {
            System.load("${nativeLibraryDir ?: throw error}/libmassiveeq_android.so")
        }
        loaded = true
    }

    /** Library and editor requests; see crates/massiveeq-android/src/library.rs. */
    @JvmStatic external fun library(dataDir: String, configDir: String, request: String): String

    /** Account sync requests; see crates/massiveeq-android/src/sync.rs. Network: call off the main thread. */
    @JvmStatic external fun sync(dataDir: String, configDir: String, request: String): String

    /** App process: validates and decodes an impulse response into the raw-float engine format. */
    @JvmStatic external fun decodeIr(inputPath: String, outputPath: String): String

    @JvmStatic external fun engineCreate(sampleRate: Int, quantum: Int): Long
    @JvmStatic external fun engineLoad(
        handle: Long,
        text: String?,
        profileDir: String?,
        trimDb: Double,
        bypassed: Boolean,
    ): String
    @JvmStatic external fun engineBind(input: ByteBuffer, output: ByteBuffer): Boolean
    @JvmStatic external fun engineUnbind()
    // High word: peak float bits. Low word: input signal flag (bit 30) and sample count.
    @JvmStatic external fun engineProcess(handle: Long, samples: Int): Long
    /** ToneSettings JSON (crates/massiveeq-dsp/src/tone.rs) to play or renew the tone; null fades it out. */
    @JvmStatic external fun engineTone(handle: Long, settings: String?): String
    @JvmStatic external fun engineLatency(handle: Long): Int
    @JvmStatic external fun engineDestroy(handle: Long)
}
