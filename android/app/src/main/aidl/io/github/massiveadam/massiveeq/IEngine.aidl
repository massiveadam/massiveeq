package io.github.massiveadam.massiveeq;

import android.os.ParcelFileDescriptor;
import io.github.massiveadam.massiveeq.IEngineListener;

/** The Shizuku engine service (uid 2000). Methods return "" on success or the error. */
interface IEngine {
    /** Registers the loopback policy and starts processing. */
    String start() = 1;
    void stop() = 2;
    /** JSON: running, frames, peak, underruns, route, latency_frames, error. */
    String status() = 3;
    /** Plays everything unprocessed. */
    String loadOff() = 4;
    /**
     * Compiles and crossfades to a profile. Convolution assets arrive as
     * descriptors containing pre-decoded raw-float impulse responses produced
     * by the app process.
     */
    String loadProfile(String text, double trimDb, boolean bypassed,
            in String[] assetNames, in ParcelFileDescriptor[] assets) = 5;
    /** Receives route changes and unexpected stops; null clears it. */
    void setListener(IEngineListener listener) = 6;
    /** JSON array of what plays now and whether it reaches the engine. */
    String players() = 7;
    /** JSON {games, unlabeled}: extra audio types to process. */
    String configure(String options) = 8;
    /**
     * ToneSettings JSON: plays a listening tone through the EQ, or updates
     * and renews it. It fades out unless renewed within five seconds; null
     * fades it out now.
     */
    String tone(String settings) = 9;

    /** Shizuku calls this transaction to destroy the user service. */
    void destroy() = 16777114;
}
